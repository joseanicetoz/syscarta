// A release build is a window, not a console program.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use eframe::egui::ViewportBuilder;
use std::path::PathBuf;
use std::process::ExitCode;
use syscarta::demo;
use syscarta::export::{render, save_atomic, Format};
use syscarta::platforms::{answer_installer, use_terminal};
use syscarta::redact::{redacted, Hide, Pseudonyms};
use syscarta::scan::{self, ScanSource};
use syscarta::ui::App;

const USAGE: &str = "\
syscarta lists the hardware in this computer. With no file, it opens its window.

  --json FILE    save a report as JSON
  --html FILE    save a report as a web page
  --text FILE    save a report as plain text
  --no-redact    keep the computer name, serials and addresses in the report
  --demo         use invented data
  --help         show this text
";

#[derive(Default)]
struct Options {
    help: bool,
    demo: bool,
    show_private: bool,
    save: Vec<(Format, PathBuf)>,
}

fn options(mut args: impl Iterator<Item = String>) -> Result<Options, String> {
    let mut found = Options::default();
    while let Some(arg) = args.next() {
        let format = match arg.as_str() {
            "--demo" => {
                found.demo = true;
                continue;
            }
            "--help" | "-h" => {
                found.help = true;
                continue;
            }
            "--no-redact" => {
                found.show_private = true;
                continue;
            }
            "--json" => Format::Json,
            "--html" => Format::WebPage,
            "--text" => Format::PlainText,
            other => return Err(format!("Unknown option {other}\n\n{USAGE}")),
        };
        let path = args.next().ok_or(format!("{arg} needs a file name"))?;
        found.save.push((format, path.into()));
    }
    Ok(found)
}

fn save_reports(options: Options) -> Result<(), String> {
    let source = if options.demo {
        demo::source()
    } else {
        ScanSource::this_computer()
    };
    let report = scan::run_blocking(source, scan::SECTION_DEADLINE);
    let hide = if options.show_private {
        Hide {
            computer_name: false,
            serials: false,
            network: false,
        }
    } else {
        Hide::default()
    };
    let (report, _) = redacted(&report, &hide, &mut Pseudonyms::new());
    for (format, path) in options.save {
        save_atomic(&path, &render(&report, format))
            .map_err(|e| format!("Could not save {}: {e}", path.display()))?;
        println!("Saved {}", path.display());
    }
    Ok(())
}

fn open_window(demo: bool) -> Result<(), String> {
    let icon = include_bytes!("../assets/icon/icon.png");
    let icon = eframe::icon_data::from_png_bytes(icon)
        .map_err(|e| format!("Could not read the icon: {e}"))?;
    let options = eframe::NativeOptions {
        viewport: ViewportBuilder::default()
            .with_icon(icon)
            .with_inner_size([1240.0, 860.0])
            .with_min_inner_size([480.0, 560.0]),
        ..Default::default()
    };
    eframe::run_native(
        "syscarta",
        options,
        Box::new(move |cc| Ok(Box::new(App::new(cc, demo)))),
    )
    .map_err(|e| format!("Could not open the window: {e}"))
}

fn main() -> ExitCode {
    answer_installer();
    let result = options(std::env::args().skip(1)).and_then(|options| {
        if options.help {
            use_terminal();
            println!("{USAGE}");
            Ok(())
        } else if options.save.is_empty() {
            open_window(options.demo)
        } else {
            use_terminal();
            save_reports(options)
        }
    });
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => {
            use_terminal();
            eprintln!("{message}");
            ExitCode::FAILURE
        }
    }
}
