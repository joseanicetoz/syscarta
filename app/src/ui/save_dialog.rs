//! Asks where to save and saves there, without holding up the window.

use super::share;
use crate::export::Format;
use eframe::egui;
use std::future::Future;
use std::pin::pin;
use std::sync::mpsc::{channel, Receiver, TryRecvError};
use std::sync::Arc;
use std::task::{Context, Poll, Wake, Waker};
use std::thread;

/// Saved, failed, or `None` if the person chose not to save.
type Outcome = Option<Result<String, String>>;

pub struct SaveDialog {
    result: Receiver<Outcome>,
}

impl SaveDialog {
    pub fn open(
        name: String,
        format: Format,
        content: String,
        ctx: &egui::Context,
        frame: &eframe::Frame,
    ) -> Self {
        let kind = match format {
            Format::WebPage => "Web page",
            Format::PlainText => "Plain text",
            Format::Json => "JSON",
        };
        // Some systems only allow this window to be made on the main thread,
        // so only the waiting happens elsewhere.
        let choice = rfd::AsyncFileDialog::new()
            .set_title("Save report")
            .set_file_name(name)
            .add_filter(kind, &[format.extension()])
            .set_parent(frame)
            .save_file();
        let (send, result) = channel();
        let ctx = ctx.clone();
        thread::spawn(move || {
            let chosen = wait_for(choice);
            // Nobody is listening once the app is closing.
            let _ = send.send(chosen.map(|file| share::save(file.path(), &content)));
            ctx.request_repaint();
        });
        Self { result }
    }

    /// `None` while the window is still open.
    pub fn outcome(&self) -> Option<Outcome> {
        match self.result.try_recv() {
            Ok(outcome) => Some(outcome),
            Err(TryRecvError::Empty) => None,
            Err(TryRecvError::Disconnected) => {
                Some(Some(Err("The save window stopped working.".into())))
            }
        }
    }
}

struct Unpark(thread::Thread);

impl Wake for Unpark {
    fn wake(self: Arc<Self>) {
        self.0.unpark();
    }
}

fn wait_for<T>(future: impl Future<Output = T>) -> T {
    let mut future = pin!(future);
    let waker = Waker::from(Arc::new(Unpark(thread::current())));
    let mut context = Context::from_waker(&waker);
    loop {
        match future.as_mut().poll(&mut context) {
            Poll::Ready(value) => return value,
            Poll::Pending => thread::park(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn waits_until_another_thread_is_done() {
        let (send, receive) = channel::<Waker>();
        thread::spawn(move || receive.recv().unwrap().wake());
        let mut asked = false;
        let answer = wait_for(std::future::poll_fn(|context| {
            if asked {
                return Poll::Ready(7);
            }
            asked = true;
            send.send(context.waker().clone()).unwrap();
            Poll::Pending
        }));
        assert_eq!(answer, 7);
    }
}
