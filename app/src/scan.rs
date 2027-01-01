//! Runs every probe on worker threads and reports sections as they finish.
//! One slow or broken source never holds up the others.

use crate::facts::{Facts, LoadFacts, MissingReason, SectionId};
use crate::model::{Field, InventoryReport, PlatformInfo, Section, SCHEMA_VERSION};
use crate::normalize;
use crate::platforms::{self, LoadSampler};
use std::collections::VecDeque;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError, Sender};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

pub struct ProbeContext {
    pub deadline: Instant,
    pub cancelled: Arc<AtomicBool>,
}

impl ProbeContext {
    pub fn is_cancelled(&self) -> bool {
        self.cancelled.load(Ordering::Relaxed)
    }

    pub fn time_left(&self) -> Duration {
        self.deadline.saturating_duration_since(Instant::now())
    }
}

/// Reads the facts for one section, on a worker thread.
pub trait Probe: Send {
    fn id(&self) -> SectionId;
    fn collect(&self, ctx: &ProbeContext) -> Facts;
}

/// A probe made from a plain function.
pub struct FnProbe<F>(pub SectionId, pub F);

impl<F: Fn(&ProbeContext) -> Facts + Send> Probe for FnProbe<F> {
    fn id(&self) -> SectionId {
        self.0
    }

    fn collect(&self, ctx: &ProbeContext) -> Facts {
        (self.1)(ctx)
    }
}

/// Takes one load reading each time it is called.
pub type LoadReader = Box<dyn FnMut() -> LoadFacts>;

/// Makes the reader on the thread that will use it, because some systems'
/// sensors cannot move between threads.
pub type OpenLoad = Box<dyn FnOnce() -> LoadReader + Send>;

/// Names to hide wherever they turn up, known without any probe.
#[derive(Debug, Clone, Default)]
pub struct KnownNames {
    pub computer: Option<String>,
    pub users: Vec<String>,
}

/// Where a scan gets its facts: this computer, or invented ones.
pub struct ScanSource {
    pub probes: Vec<Box<dyn Probe>>,
    pub load: OpenLoad,
    pub platform: PlatformInfo,
    pub names: KnownNames,
}

impl ScanSource {
    pub fn this_computer() -> Self {
        Self {
            probes: platforms::probes(),
            load: Box::new(|| {
                let mut sampler = LoadSampler::new();
                Box::new(move || sampler.sample())
            }),
            platform: platforms::platform_info(),
            names: platforms::known_names(),
        }
    }
}

/// One load reading, ready to show.
pub fn read_load(reader: &mut LoadReader) -> Vec<Field> {
    normalize::load_fields(&reader())
}

/// Repeated load readings, taken on their own thread. Starts paused.
pub struct LoadWatch {
    pub latest: Receiver<Vec<Field>>,
    active: Sender<bool>,
}

impl LoadWatch {
    pub fn set_active(&self, active: bool) {
        // Fails only if the reader itself crashed; the last reading stays.
        let _ = self.active.send(active);
    }
}

/// Reads the load every so often while active, and does nothing otherwise.
/// Dropping the watch ends it.
pub fn watch_load(open: OpenLoad, every: Duration, wake: impl Fn() + Send + 'static) -> LoadWatch {
    let (active, control) = channel();
    let (send, latest) = channel();
    thread::spawn(move || {
        let mut reader = open();
        let mut on = false;
        loop {
            let change = if on {
                control.recv_timeout(every)
            } else {
                control.recv().map_err(|_| RecvTimeoutError::Disconnected)
            };
            match change {
                Ok(active) => on = active,
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => return,
            }
            if on {
                if send.send(read_load(&mut reader)).is_err() {
                    return;
                }
                wake();
            }
        }
    });
    LoadWatch { latest, active }
}

/// How long one section may take before the scan goes on without it.
pub const SECTION_DEADLINE: Duration = Duration::from_secs(5);
const WORKERS: usize = 4;
/// How often a waiting scan checks whether it was cancelled.
const CANCEL_CHECK: Duration = Duration::from_millis(50);

pub enum ScanEvent {
    Started,
    SectionFinished(Section),
    Finished(InventoryReport),
}

/// A running scan. Dropping it cancels the scan.
pub struct ScanHandle {
    pub events: Receiver<ScanEvent>,
    cancelled: Arc<AtomicBool>,
}

impl ScanHandle {
    pub fn cancel(&self) {
        self.cancelled.store(true, Ordering::Relaxed);
    }
}

impl Drop for ScanHandle {
    fn drop(&mut self) {
        self.cancel();
    }
}

/// Starts a scan. `wake` is called after each event is sent.
pub fn start(
    source: ScanSource,
    deadline: Duration,
    wake: impl Fn() + Send + Sync + 'static,
) -> ScanHandle {
    let (send, events) = channel();
    let cancelled = Arc::new(AtomicBool::new(false));
    let flag = cancelled.clone();
    thread::spawn(move || {
        coordinate(source, deadline, &flag, |event| {
            let sent = send.send(event).is_ok();
            wake();
            sent
        });
    });
    ScanHandle { events, cancelled }
}

/// Scans and waits for the whole report.
pub fn run_blocking(source: ScanSource, deadline: Duration) -> InventoryReport {
    let mut report = None;
    coordinate(source, deadline, &Arc::default(), |event| {
        if let ScanEvent::Finished(finished) = event {
            report = Some(finished);
        }
        true
    });
    report.expect("a scan that is not cancelled always finishes")
}

struct Running {
    id: SectionId,
    deadline: Instant,
}

/// `emit` returns false once nobody is listening.
fn coordinate(
    source: ScanSource,
    limit: Duration,
    cancelled: &Arc<AtomicBool>,
    mut emit: impl FnMut(ScanEvent) -> bool,
) {
    let mut emit = |event| !cancelled.load(Ordering::Relaxed) && emit(event);
    if !emit(ScanEvent::Started) {
        return;
    }
    let load = sample_load(source.load);
    let (done, results) = channel();
    let mut waiting: VecDeque<_> = source.probes.into();
    let mut running: Vec<Running> = Vec::new();
    let mut sections: Vec<(SectionId, Section)> = Vec::new();

    while !(waiting.is_empty() && running.is_empty()) {
        while running.len() < WORKERS {
            let Some(probe) = waiting.pop_front() else {
                break;
            };
            let deadline = Instant::now() + limit;
            running.push(Running {
                id: probe.id(),
                deadline,
            });
            let ctx = ProbeContext {
                deadline,
                cancelled: cancelled.clone(),
            };
            run(probe, ctx, done.clone());
        }

        let mut finished = Vec::new();
        match results.recv_timeout(next_wait(&running)) {
            // A result for a section that already timed out is dropped.
            Ok((id, facts)) if running.iter().any(|r| r.id == id) => finished.push((id, facts)),
            Ok(_) | Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => unreachable!("this function holds a sender"),
        }
        let now = Instant::now();
        for r in &running {
            if r.deadline <= now && !finished.iter().any(|(id, _)| *id == r.id) {
                finished.push((r.id, unread(r.id, MissingReason::TimedOut)));
            }
        }
        // A probe past its deadline keeps its thread, because a stuck system
        // call cannot be stopped, but no longer counts as a worker.
        running.retain(|r| !finished.iter().any(|(id, _)| *id == r.id));
        for (id, facts) in finished {
            let section = normalize::section(&facts);
            sections.push((id, section.clone()));
            if !emit(ScanEvent::SectionFinished(section)) {
                return;
            }
        }
        if cancelled.load(Ordering::Relaxed) {
            return;
        }
    }

    sections.sort_by_key(|(id, _)| SectionId::ALL.iter().position(|other| other == id));
    let sections: Vec<Section> = sections.into_iter().map(|(_, s)| s).collect();
    emit(ScanEvent::Finished(report(
        sections,
        &load,
        limit,
        source.platform,
        source.names,
    )));
}

fn next_wait(running: &[Running]) -> Duration {
    let next = running.iter().map(|r| r.deadline).min();
    let left = next.map_or(Duration::ZERO, |d| {
        d.saturating_duration_since(Instant::now())
    });
    left.min(CANCEL_CHECK)
}

fn unread(id: SectionId, reason: MissingReason) -> Facts {
    Facts::all_missing(id, reason, platforms::backend_name())
}

fn run(probe: Box<dyn Probe>, ctx: ProbeContext, done: Sender<(SectionId, Facts)>) {
    thread::spawn(move || {
        let id = probe.id();
        let facts = catch_unwind(AssertUnwindSafe(|| probe.collect(&ctx)))
            .unwrap_or_else(|_| unread(id, MissingReason::Failed));
        // Fails only when the scan is over and nobody wants the answer.
        let _ = done.send((id, facts));
    });
}

fn sample_load(open: OpenLoad) -> Receiver<Vec<Field>> {
    let (send, load) = channel();
    thread::spawn(move || {
        let _ = send.send(read_load(&mut open()));
    });
    load
}

fn report(
    sections: Vec<Section>,
    load: &Receiver<Vec<Field>>,
    limit: Duration,
    platform: PlatformInfo,
    names: KnownNames,
) -> InventoryReport {
    let hostname = sections
        .iter()
        .find_map(|s| s.field("os", "computer_name")?.value.clone())
        .or(names.computer)
        .unwrap_or_default();
    let load = load.recv_timeout(limit.max(Duration::from_secs(1)));
    InventoryReport {
        schema_version: SCHEMA_VERSION,
        generated_at: chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true),
        collector_version: env!("CARGO_PKG_VERSION").into(),
        platform,
        identity: crate::model::Identity {
            hostname,
            machine_id: None,
            usernames: names.users,
        },
        sections,
        live_status: load.unwrap_or_default(),
        warnings: vec![
            "Load and temperature are one reading from the time of the scan. They do not show \
             whether a part is healthy."
                .into(),
        ],
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::facts::MissingReason;
    use crate::model::Completeness;
    use std::thread::sleep;

    const DEADLINE: Duration = Duration::from_millis(200);

    fn source(probes: Vec<Box<dyn Probe>>) -> ScanSource {
        ScanSource {
            probes,
            // Real sensors can be slow to start on a busy computer.
            load: Box::new(|| {
                Box::new(|| LoadFacts::all_missing(MissingReason::NotPresent, "test"))
            }),
            ..ScanSource::this_computer()
        }
    }

    fn good(id: SectionId, delay_ms: u64) -> Box<dyn Probe> {
        Box::new(FnProbe(id, move |_: &ProbeContext| {
            sleep(Duration::from_millis(delay_ms));
            // Nothing missing for a reason, so the section is complete.
            Facts::all_missing(id, MissingReason::NotPresent, "test")
        }))
    }

    fn hung(id: SectionId) -> Box<dyn Probe> {
        good(id, 3000)
    }

    fn events(handle: &ScanHandle) -> Vec<ScanEvent> {
        handle.events.iter().collect()
    }

    fn finished_ids(events: &[ScanEvent]) -> Vec<&str> {
        events
            .iter()
            .filter_map(|e| match e {
                ScanEvent::SectionFinished(s) => Some(s.id.as_str()),
                _ => None,
            })
            .collect()
    }

    fn report(events: Vec<ScanEvent>) -> InventoryReport {
        match events.into_iter().last() {
            Some(ScanEvent::Finished(report)) => report,
            _ => panic!("the scan did not finish"),
        }
    }

    fn timed_out(report: &InventoryReport, id: &str) -> bool {
        let s = report.sections.iter().find(|s| s.id == id).unwrap();
        s.items
            .iter()
            .flat_map(|i| &i.fields)
            .all(|f| f.missing == Some(MissingReason::TimedOut))
    }

    #[test]
    fn sections_arrive_as_they_finish() {
        let probes = vec![good(SectionId::Cpu, 100), good(SectionId::Os, 0)];
        let all = events(&start(source(probes), DEADLINE, || {}));
        assert!(matches!(all[0], ScanEvent::Started));
        assert_eq!(finished_ids(&all), ["os", "cpu"]);
    }

    #[test]
    fn a_hung_probe_times_out_alone() {
        let probes = vec![hung(SectionId::Storage), good(SectionId::Os, 0)];
        let r = report(events(&start(source(probes), DEADLINE, || {})));
        assert!(timed_out(&r, "storage"));
        assert!(!timed_out(&r, "os"));
        let storage = &r.sections[0];
        assert_eq!(storage.completeness, Completeness::Unavailable);
        assert_eq!(storage.gaps, ["Storage took too long to read."]);
    }

    #[test]
    fn a_panicking_probe_becomes_failed() {
        let bad: Box<dyn Probe> = Box::new(FnProbe(SectionId::Cpu, |_: &ProbeContext| {
            panic!("on purpose, for a test")
        }));
        let r = report(events(&start(source(vec![bad]), DEADLINE, || {})));
        assert_eq!(r.sections[0].gaps, ["Processor could not be read."]);
    }

    #[test]
    fn hung_probes_do_not_use_up_the_workers() {
        let (stuck, fine) = SectionId::ALL.split_at(4);
        let mut probes: Vec<_> = stuck.iter().map(|id| hung(*id)).collect();
        probes.extend(fine.iter().map(|id| good(*id, 0)));
        let r = report(events(&start(source(probes), DEADLINE, || {})));
        for id in stuck {
            assert!(timed_out(&r, id.as_str()));
        }
        for id in fine {
            assert!(!timed_out(&r, id.as_str()));
        }
    }

    #[test]
    fn cancel_stops_events() {
        let handle = start(source(vec![good(SectionId::Cpu, 100)]), DEADLINE, || {});
        handle.cancel();
        assert!(finished_ids(&events(&handle)).is_empty());
    }

    #[test]
    fn late_results_from_an_old_scan_never_reach_a_new_one() {
        let old = start(source(vec![good(SectionId::Cpu, 100)]), DEADLINE, || {});
        drop(old);
        let new = start(source(vec![good(SectionId::Os, 150)]), DEADLINE, || {});
        assert_eq!(finished_ids(&events(&new)), ["os"]);
    }

    #[test]
    fn finished_report_is_in_summary_order() {
        let probes = SectionId::ALL.iter().rev().map(|id| good(*id, 0)).collect();
        let r = run_blocking(source(probes), DEADLINE);
        let ids: Vec<_> = r.sections.iter().map(|s| s.id.as_str()).collect();
        assert_eq!(ids, SectionId::ALL.map(SectionId::as_str));
        assert!(r.live_status.iter().any(|f| f.key == "cpu_load"));
    }

    #[test]
    fn every_event_wakes_the_window() {
        let wakes = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let counter = wakes.clone();
        let handle = start(source(vec![good(SectionId::Os, 0)]), DEADLINE, move || {
            counter.fetch_add(1, Ordering::SeqCst);
        });
        let count = events(&handle).len();
        assert_eq!(wakes.load(Ordering::SeqCst), count);
    }

    #[test]
    fn load_is_read_only_while_it_is_shown() {
        let reads = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let counter = reads.clone();
        let reader: OpenLoad = Box::new(|| {
            Box::new(move || {
                counter.fetch_add(1, Ordering::SeqCst);
                LoadFacts::all_missing(MissingReason::NotPresent, "test")
            })
        });
        let watch = watch_load(reader, Duration::from_millis(20), || {});
        sleep(Duration::from_millis(80));
        assert_eq!(reads.load(Ordering::SeqCst), 0, "starts paused");
        watch.set_active(true);
        assert!(watch.latest.recv_timeout(Duration::from_secs(2)).is_ok());
        assert!(watch.latest.recv_timeout(Duration::from_secs(2)).is_ok());
        watch.set_active(false);
        sleep(Duration::from_millis(60));
        let paused = reads.load(Ordering::SeqCst);
        sleep(Duration::from_millis(80));
        assert_eq!(reads.load(Ordering::SeqCst), paused);
    }

    #[test]
    fn the_computer_name_is_known_even_if_the_system_section_fails() {
        let bad: Box<dyn Probe> = Box::new(FnProbe(SectionId::Os, |_: &ProbeContext| {
            panic!("broken on purpose")
        }));
        let source = ScanSource {
            names: KnownNames {
                computer: Some("WORKSHOP-PC".into()),
                users: vec!["jane".into()],
            },
            ..source(vec![bad])
        };
        let identity = run_blocking(source, DEADLINE).identity;
        assert_eq!(identity.hostname, "WORKSHOP-PC");
        assert_eq!(identity.usernames, ["jane"]);
    }
}
