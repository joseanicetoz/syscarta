//! The screens, driven the way a person drives them.

use eframe::egui::{self, accesskit::Role, Key};
use egui_kittest::kittest::{NodeT, Queryable};
use egui_kittest::Harness;
use std::sync::OnceLock;
use syscarta::export::Format;
use syscarta::facts::*;
use syscarta::model::{InventoryReport, Section};
use syscarta::ui::share::{self, ShareAction, ShareState};
use syscarta::ui::summary::{self, Match, SummaryAction, SummaryState};
use syscarta::ui::{load, theme};
use syscarta::{demo, normalize, scan};

fn report() -> InventoryReport {
    static REPORT: OnceLock<InventoryReport> = OnceLock::new();
    REPORT
        .get_or_init(|| scan::run_blocking(demo::source(), scan::SECTION_DEADLINE))
        .clone()
}

fn section<'a>(report: &'a mut InventoryReport, id: &str) -> &'a mut Section {
    report.sections.iter_mut().find(|s| s.id == id).unwrap()
}

/// Shows a screen in a window of the given width, with the app's own fonts.
fn window<'a, S: 'a>(
    width: f32,
    state: S,
    mut show: impl FnMut(&mut egui::Ui, &mut S) + 'a,
) -> Harness<'a, S> {
    let mut ready = false;
    let mut harness = Harness::builder()
        .with_size([width, 1400.0])
        .build_ui_state(
            move |ui, state: &mut S| {
                if ready {
                    show(ui, state);
                } else {
                    theme::install(ui.ctx());
                    ready = true;
                }
            },
            state,
        );
    harness.run();
    harness
}

struct Screen {
    state: SummaryState,
    report: InventoryReport,
    action: Option<SummaryAction>,
}

fn summary_of(report: InventoryReport, state: SummaryState) -> Harness<'static, Screen> {
    let screen = Screen {
        state,
        report,
        action: None,
    };
    window(1240.0, screen, |ui, s| {
        if let Some(action) = summary::show(ui, &mut s.state, &s.report) {
            s.action = Some(action);
        }
    })
}

fn summary_screen() -> Harness<'static, Screen> {
    summary_of(report(), SummaryState::default())
}

const PARTS: [&str; 8] = [
    "Processor",
    "Memory",
    "Graphics",
    "Storage",
    "Motherboard",
    "Network",
    "Connected devices",
    "System",
];

fn row<'a, S>(h: &'a Harness<'_, S>, part: &str) -> egui_kittest::Node<'a> {
    let start = format!("{part}: ");
    h.get_all_by_role(Role::Button)
        .find(|n| {
            n.accesskit_node()
                .label()
                .is_some_and(|l| l.starts_with(&start))
        })
        .unwrap_or_else(|| panic!("no row for {part}"))
}

fn two_modules() -> Section {
    let empty = |name: &str| MemorySlot {
        locator: Reading::found(name.into(), "SMBIOS"),
        module: None,
    };
    let full = |name: &str| MemorySlot {
        module: Some(MemoryModule {
            capacity_bytes: Reading::found(16 << 30, "SMBIOS"),
            ..MemoryModule::all_missing(MissingReason::NotPresent, "SMBIOS")
        }),
        ..empty(name)
    };
    normalize::section(&Facts::Memory(MemoryFacts {
        usable_bytes: Reading::found(31 << 30, "s"),
        soldered_bytes: Reading::missing(MissingReason::NotPresent, "s"),
        slots: Reading::found(vec![empty("A1"), full("A2")], "SMBIOS"),
    }))
}

// Plain helpers

#[test]
fn drive_bars_scale_to_the_largest_drive() {
    let d = summary::drives(section(&mut report(), "storage"));
    assert_eq!(d.len(), 2);
    assert!((d[0].width - 0.5).abs() < 0.01 && (d[1].width - 1.0).abs() < 0.01);
    assert!((d[0].fill.unwrap() - 0.62).abs() < 0.01);
    assert_eq!(d[0].caption, "Samsung 990 PRO, 2 TB. 1.24 TB used on /");
}

#[test]
fn drive_without_volumes_has_no_fill_and_says_no_volumes_found() {
    let mut r = report();
    let s = section(&mut r, "storage");
    s.items.retain(|i| i.parent.as_deref() != Some("drive-0"));
    let d = summary::drives(s);
    assert_eq!(d[0].fill, None);
    assert_eq!(d[0].caption, "Samsung 990 PRO, 2 TB. No volumes found");
}

#[test]
fn drive_whose_volumes_were_not_read_does_not_claim_to_have_none() {
    let s = normalize::section(&Facts::Storage(StorageFacts {
        drives: Reading::found(
            vec![Drive {
                name: Reading::found("Example".into(), "s"),
                volumes: Reading::missing(MissingReason::Failed, "s"),
                ..Drive::all_missing(MissingReason::NotPresent, "s")
            }],
            "s",
        ),
    }));
    let d = summary::drives(&s);
    assert_eq!(d[0].caption, "Example. Volumes could not be read");
}

#[test]
fn soldered_memory_draws_no_slots() {
    let s = normalize::section(&Facts::Memory(MemoryFacts {
        usable_bytes: Reading::found(8 << 30, "s"),
        soldered_bytes: Reading::missing(MissingReason::NotPresent, "s"),
        slots: Reading::missing(MissingReason::NotPresent, "s"),
    }));
    assert!(summary::slots(&s).is_empty());
    let slots = summary::slots(&two_modules());
    assert_eq!(slots[0].module, None);
    assert_eq!(slots[1].name, "A2");
    assert_eq!(slots[1].module.as_deref(), Some("16 GB"));
}

#[test]
fn search_finds_headings_and_single_values() {
    let mut r = report();
    let gpu = section(&mut r, "graphics");
    assert_eq!(summary::matches(gpu, " geforce "), Match::Heading);
    assert_eq!(summary::matches(gpu, ""), Match::Heading);
    assert_eq!(summary::matches(gpu, "zebra"), Match::None);
    let fields = |query| match summary::matches(gpu, query) {
        Match::Fields(keys) => keys,
        other => panic!("{other:?}"),
    };
    assert_eq!(fields("3840"), ["display-0/resolution"]);
    // Finding a device by name shows all there is to know about it.
    assert_eq!(fields("dell").len(), 3);
}

// The Summary

#[test]
fn summary_lists_eight_rows_in_order() {
    let h = summary_screen();
    let tops: Vec<f32> = PARTS.iter().map(|p| row(&h, p).rect().top()).collect();
    assert!(tops.is_sorted(), "{tops:?}");
    assert!(h.query_by_label("WORKSHOP-PC").is_some());
}

#[test]
fn opening_a_row_shows_values_and_sources() {
    let mut h = summary_screen();
    assert!(h.query_by_label("Threads").is_none());
    row(&h, "Processor").click();
    h.run();
    h.get_by_label("Threads");
    h.get_by_label("32");
    assert!(h.query_all_by_label("/proc/cpuinfo").count() > 0);
    row(&h, "Processor").click();
    h.run();
    assert!(h.query_by_label("Threads").is_none());
}

#[test]
fn rows_open_from_the_keyboard() {
    let mut h = summary_screen();
    row(&h, "Processor").focus();
    h.run();
    h.key_press(Key::Enter);
    h.run();
    h.get_by_label("Threads");
}

#[test]
fn clicking_a_value_copies_it() {
    let mut h = summary_screen();
    row(&h, "Processor").click();
    h.run();
    h.get_by_label("32").click();
    h.run();
    assert_eq!(h.state().action, Some(SummaryAction::Copy("32".into())));
}

#[test]
fn buttons_ask_for_a_scan_or_the_share_screen() {
    let mut h = summary_screen();
    h.get_by_label("Rescan").click();
    h.run();
    assert_eq!(h.state().action, Some(SummaryAction::Rescan));
    h.get_by_label("Share report").click();
    h.run();
    assert_eq!(h.state().action, Some(SummaryAction::Share));
}

#[test]
fn complete_sections_show_no_badge() {
    let h = summary_screen();
    for word in ["Complete", "Partial", "Unavailable"] {
        assert!(h.query_by_label_contains(word).is_none(), "{word}");
    }
}

#[test]
fn a_gap_shows_its_message_and_no_retry_button() {
    let h = summary_screen();
    h.get_by_label("Slots and modules need administrator access.");
    assert!(h.query_by_label_contains("Retry").is_none());
}

#[test]
fn search_opens_matching_rows() {
    let state = SummaryState {
        search: "3840".into(),
        ..Default::default()
    };
    let h = summary_of(report(), state);
    row(&h, "Graphics");
    h.get_by_label("Resolution");
    assert!(
        h.query_by_label("Refresh rate").is_none(),
        "only what matched"
    );
    assert!(h.query_by_label_contains("Processor: ").is_none());
}

#[test]
fn search_with_no_match_says_so() {
    let state = SummaryState {
        search: "zebra".into(),
        ..Default::default()
    };
    summary_of(report(), state).get_by_label_contains("Nothing matches that search.");
}

#[test]
fn scanning_rows_say_scanning() {
    let mut r = report();
    r.sections.truncate(2);
    let state = SummaryState {
        scanning: true,
        ..Default::default()
    };
    let h = summary_of(r, state);
    row(&h, "Memory");
    assert_eq!(h.query_all_by_label("Scanning").count(), 6);
    for part in PARTS {
        assert!(h.query_all_by_label_contains(part).count() > 0, "{part}");
    }
}

#[test]
fn demo_data_is_always_labelled() {
    let state = SummaryState {
        demo: true,
        ..Default::default()
    };
    summary_of(report(), state).get_by_label("Demo data");
    assert!(summary_screen().query_by_label("Demo data").is_none());
}

#[test]
fn nothing_is_cut_off_in_a_narrow_window() {
    let mut r = report();
    *section(&mut r, "memory") = two_modules();
    let state = SummaryState {
        open: ["cpu", "storage", "network"].map(String::from).into(),
        ..Default::default()
    };
    let h = window(480.0, (state, r), |ui, (state, r)| {
        summary::show(ui, state, r);
    });
    for node in h.query_all_by(|n| n.label().is_some() || n.value().is_some()) {
        let rect = node.rect();
        assert!(
            rect.left() >= 0.0 && rect.right() <= 480.5,
            "{:?} spans {rect:?}",
            node.accesskit_node().label()
        );
    }
}

// Load

#[test]
fn temperature_says_when_it_is_not_available() {
    let show = |fields| window(1240.0, fields, |ui, f: &mut Vec<_>| load::show(ui, f));
    let mut fields = report().live_status;
    let h = show(fields.clone());
    h.get_by_label("Processor load, 14%");
    h.get_by_label("Memory in use, 11.8 of 31 GB");
    h.get_by_label("Processor temperature, 46 °C");
    fields.retain(|f| f.key != "cpu_temperature");
    fields.extend(
        normalize::load_fields(&LoadFacts::all_missing(MissingReason::NotSupported, "s"))
            .into_iter()
            .filter(|f| f.key == "cpu_temperature"),
    );
    show(fields).get_by_label("Processor temperature, Not available");
    show(Vec::new()).get_by_label("Processor temperature, Reading");
}

#[test]
fn a_report_cannot_be_shared_until_the_scan_is_done() {
    let state = SummaryState {
        scanning: true,
        ..Default::default()
    };
    let mut h = summary_of(report(), state);
    h.get_by_label("Share report").click();
    h.run();
    assert_eq!(h.state().action, None);
}

// Share report

type Share = (ShareState, InventoryReport, Option<ShareAction>);

fn share_screen() -> Harness<'static, Share> {
    let state = (ShareState::default(), report(), None);
    window(1240.0, state, |ui, (state, report, action)| {
        if let Some(a) = share::show(ui, state, report) {
            *action = Some(a);
        }
    })
}

fn format_box<'a>(h: &'a Harness<'_, Share>) -> egui_kittest::Node<'a> {
    h.get_by_role(Role::ComboBox)
}

fn choose_format(h: &mut Harness<Share>, name: &str) {
    format_box(h).click();
    h.run();
    h.get_all_by_label(name)
        .find(|n| n.accesskit_node().role() == Role::Button)
        .unwrap_or_else(|| panic!("{name} is not in the list"))
        .click();
    h.run();
}

/// All words on the screen, including those read out but drawn by hand.
fn words(h: &Harness<Share>) -> String {
    let nodes = h.query_all_by(|_| true);
    nodes
        .filter_map(|n| {
            let n = n.accesskit_node();
            n.label().or_else(|| n.value())
        })
        .collect::<Vec<_>>()
        .join("\n")
}

const PRIVATE: [&str; 5] = [
    "WORKSHOP-PC",
    "DEMO-SSD-204417",
    "DEMO-HDD-0X4M1",
    "02:4B:7E:19:C3:5A",
    "192.168.4.18",
];

#[test]
fn share_hides_everything_when_the_screen_opens() {
    let h = share_screen();
    h.get_by_label("6 private details hidden");
    h.get_by_label("Demo data");
    for format in [Format::WebPage, Format::PlainText, Format::Json] {
        let out = h.state().0.output(&h.state().1, format);
        for private in PRIVATE {
            assert!(!out.contains(private), "{private} in {format:?}");
        }
    }
    assert!(h
        .query_by_label_contains("Anyone with this report")
        .is_none());
}

#[test]
fn share_switches_list_original_and_replacement() {
    let mut h = share_screen();
    h.get_by_label_contains("192.168.4.18 becomes 192.168.x.x");
    h.get_by_label_contains("WORKSHOP-PC becomes <host-");
    h.get_by_label("Hide network addresses").click();
    h.run();
    h.get_by_label("192.168.4.18 will be visible");
}

#[test]
fn share_calls_a_value_hidden_whatever_its_case() {
    let mut r = report();
    let storage = section(&mut r, "storage");
    let fields = storage.items.iter_mut().flat_map(|i| &mut i.fields);
    let serial = fields.into_iter().find(|f| f.key == "serial").unwrap();
    serial.value = Some("workshop-pc".into());
    let state = (ShareState::default(), r, None);
    let h = window(1240.0, state, |ui, (state, report, action)| {
        *action = share::show(ui, state, report);
    });
    h.get_by_label_contains("workshop-pc becomes <host-");
    assert!(h.query_by_label_contains("will be visible").is_none());
}

#[test]
fn share_turning_a_switch_off_warns_and_updates_the_preview() {
    let mut h = share_screen();
    h.get_by_label("Hide serial numbers").click();
    h.run();
    h.get_by_label("Anyone with this report will see your serial numbers.");
    h.get_by_label("4 private details hidden");
    // In the preview as a value of its own.
    h.get_by_label("DEMO-SSD-204417");
    h.get_by_label("Hide computer name").click();
    h.get_by_label("Hide network addresses").click();
    h.run();
    h.get_by_label("Nothing is hidden");
    h.get_by_label(
        "Anyone with this report will see your computer name, serial numbers and network addresses.",
    );
}

#[test]
fn share_preview_matches_the_saved_file() {
    for (button, format) in [
        ("Web page", Format::WebPage),
        ("Plain text", Format::PlainText),
        ("JSON", Format::Json),
    ] {
        let mut h = share_screen();
        choose_format(&mut h, button);
        let saved = h.state().0.output(&h.state().1, format);
        let shown = words(&h);
        if format != Format::WebPage {
            assert!(shown.contains(saved.trim_end()), "{button}");
            continue;
        }
        // Every piece of text in the page's body is on the screen.
        let body = saved.split_once("<body>").unwrap().1;
        for piece in body.split('<').filter_map(|p| p.split_once('>')) {
            let plain = piece
                .1
                .replace("&lt;", "<")
                .replace("&gt;", ">")
                .replace("&amp;", "&");
            assert!(
                shown.contains(plain.trim()),
                "{plain} is not in the preview"
            );
        }
    }
}

#[test]
fn share_copy_uses_the_same_choices() {
    let mut h = share_screen();
    h.get_by_label("Hide serial numbers").click();
    choose_format(&mut h, "JSON");
    h.get_by_label("Copy as text").click();
    h.run();
    let (state, report, action) = h.state();
    assert_eq!(*action, Some(ShareAction::CopyText));
    let text = state.output(report, Format::PlainText);
    assert!(text.contains("DEMO-SSD-204417") && !text.contains("WORKSHOP-PC"));
}

#[test]
fn share_buttons_save_and_go_back() {
    let mut h = share_screen();
    h.get_by_label("Save report").click();
    h.run();
    assert_eq!(h.state().2, Some(ShareAction::Save));
    h.get_by_label("Back to summary").click();
    h.run();
    assert_eq!(h.state().2, Some(ShareAction::Back));
}

#[test]
fn share_file_name_never_contains_the_computer_name() {
    let mut r = report();
    // Noon, so it is the same day in nearly every time zone.
    r.generated_at = "2027-01-01T12:00:00Z".into();
    let name = |format| share::suggested_name(&r, format);
    assert_eq!(name(Format::WebPage), "hardware-report-2027-01-01.html");
    assert_eq!(name(Format::PlainText), "hardware-report-2027-01-01.txt");
    assert_eq!(name(Format::Json), "hardware-report-2027-01-01.json");
}

#[test]
fn share_a_failed_save_says_why_and_keeps_the_choices() {
    let mut h = share_screen();
    h.get_by_label("Hide serial numbers").click();
    choose_format(&mut h, "JSON");
    let missing = std::env::temp_dir().join("syscarta-no-such-folder/report.json");
    h.state_mut().0.save_finished(share::save(&missing, "text"));
    h.run();
    h.get_by_label_contains("Could not save report.json: ");
    let state = &h.state().0;
    assert!(!state.hide.serials && state.hide.computer_name);
    assert_eq!(state.format, Format::Json);
}

#[test]
fn share_replacements_stay_while_open_and_change_at_the_next_opening() {
    let mut h = share_screen();
    let text = |h: &Harness<Share>| h.state().0.output(&h.state().1, Format::PlainText);
    let first = text(&h);
    h.get_by_label("Hide serial numbers").click();
    h.run();
    h.get_by_label("Hide serial numbers").click();
    h.run();
    assert_eq!(text(&h), first);
    h.state_mut().0.reopen();
    h.run();
    assert_ne!(text(&h), first);
}

#[test]
fn share_nothing_is_cut_off_in_a_narrow_window() {
    let h = window(
        480.0,
        (ShareState::default(), report()),
        |ui, (state, r)| {
            share::show(ui, state, r);
        },
    );
    for node in h.query_all_by(|n| n.label().is_some() || n.value().is_some()) {
        let rect = node.rect();
        assert!(rect.left() >= 0.0 && rect.right() <= 480.5, "{rect:?}");
    }
}

#[test]
fn values_with_the_same_key_in_two_open_rows_stay_apart() {
    let mut h = summary_screen();
    row(&h, "Graphics").click();
    h.run();
    row(&h, "Network").click();
    h.run();
    h.query_all_by_label("GeForce RTX 4070 Ti SUPER")
        .rfind(|n| n.accesskit_node().role() == Role::Button)
        .expect("the card's name can be copied")
        .click();
    h.run();
    let copied = SummaryAction::Copy("GeForce RTX 4070 Ti SUPER".into());
    assert_eq!(h.state().action, Some(copied));
}

#[test]
fn the_page_follows_keyboard_focus() {
    let mut h = summary_screen();
    h.state_mut().state.open = ["cpu", "graphics", "storage", "network", "os"]
        .map(String::from)
        .into();
    h.set_size(egui::vec2(1000.0, 560.0));
    h.run();
    for press in 0..40 {
        h.key_press(Key::Tab);
        h.run();
        let Some(focus) = h.query_all_by(|_| true).find(|n| n.is_focused()) else {
            continue;
        };
        let rect = focus.rect();
        assert!(
            rect.top() < 560.0 && rect.bottom() > 0.0,
            "press {press}: {rect:?}"
        );
    }
}

#[test]
fn share_says_device_names_can_hold_a_persons_name() {
    share_screen().get_by_label_contains("Device names can contain a person's name.");
}

#[test]
fn the_wheel_reaches_the_last_row() {
    let mut h = summary_screen();
    h.state_mut().state.open = ["cpu", "graphics", "storage", "network", "os"]
        .map(String::from)
        .into();
    h.set_size(egui::vec2(1000.0, 560.0));
    h.run();
    h.input_mut()
        .events
        .push(egui::Event::PointerMoved(egui::pos2(500.0, 400.0)));
    h.run();
    for _ in 0..40 {
        h.input_mut().events.push(egui::Event::MouseWheel {
            unit: egui::MouseWheelUnit::Point,
            delta: egui::vec2(0.0, -200.0),
            modifiers: egui::Modifiers::NONE,
        });
        h.run_steps(8);
    }
    let last = row(&h, "System").rect();
    assert!(last.bottom() <= 560.0, "{last:?}");
}

#[test]
fn a_row_opened_by_search_closes_when_clicked() {
    let state = SummaryState {
        search: "3840".into(),
        ..Default::default()
    };
    let mut h = summary_of(report(), state);
    h.get_by_label("Resolution");
    row(&h, "Graphics").click();
    h.run();
    assert!(h.query_by_label("Resolution").is_none());
    row(&h, "Graphics").click();
    h.run();
    h.get_by_label("Resolution");

    // Closing it lasts only for that search, and changes nothing afterwards.
    row(&h, "Graphics").click();
    h.run();
    h.state_mut().state.search = "384".into();
    h.run();
    h.get_by_label("Resolution");
    h.state_mut().state.search.clear();
    h.run();
    assert!(h.state().state.open.is_empty());
    assert!(h.query_by_label("Resolution").is_none());
}

#[test]
fn very_many_slots_become_one_line() {
    let slot = |n: u64| MemorySlot {
        locator: Reading::found(format!("DIMM {n}"), "SMBIOS"),
        module: (n < 96).then(|| MemoryModule {
            capacity_bytes: Reading::found(64 << 30, "SMBIOS"),
            ..MemoryModule::all_missing(MissingReason::NotPresent, "SMBIOS")
        }),
    };
    let mut r = report();
    *section(&mut r, "memory") = normalize::section(&Facts::Memory(MemoryFacts {
        usable_bytes: Reading::found(6000 << 30, "s"),
        soldered_bytes: Reading::missing(MissingReason::NotPresent, "s"),
        slots: Reading::found((0..128).map(slot).collect(), "SMBIOS"),
    }));
    let h = summary_of(r, SummaryState::default());
    let height = row(&h, "Memory").rect().height();
    assert!(height < 260.0, "{height}");
    h.get_by_label("96 with 64 GB, 32 empty");
}

#[test]
fn the_format_is_a_dropdown_that_shows_the_choice() {
    let mut h = share_screen();
    let shown = |h: &Harness<Share>| format_box(h).accesskit_node().value();
    assert_eq!(shown(&h).as_deref(), Some("Web page"));
    assert!(h.query_by_label("Plain text").is_none(), "closed at first");
    choose_format(&mut h, "Plain text");
    assert_eq!(h.state().0.format, Format::PlainText);
    assert_eq!(shown(&h).as_deref(), Some("Plain text"));
    assert!(h.query_by_label("JSON").is_none(), "closed after choosing");
}

#[test]
fn rescan_and_share_are_icons_with_names() {
    let mut h = summary_screen();
    for name in ["Rescan", "Share report"] {
        let size = h.get_by_label(name).rect().size();
        assert_eq!(size, egui::vec2(44.0, 44.0), "{name}");
    }
    h.get_by_label("Rescan").hover();
    h.run_steps(60);
    assert!(h.query_all_by_label("Rescan").count() > 1, "has a tooltip");
}

#[test]
fn a_running_scan_is_said_at_the_top() {
    let state = SummaryState {
        scanning: true,
        ..Default::default()
    };
    summary_of(report(), state).get_by_label_contains("Scanning this computer.");
}

#[test]
fn part_names_are_as_large_as_the_computer_name() {
    let mut r = report();
    r.sections.retain(|s| s.id != "os");
    let headline = section(&mut r, "cpu").headline.clone();
    let h = summary_of(r, SummaryState::default());
    let height = |label: &str| h.get_by_label(label).rect().height();
    assert_eq!(height(&headline), height("WORKSHOP-PC"));
    let waiting = h.get_all_by_label("Not scanned").next().unwrap();
    assert_eq!(waiting.rect().height(), height("WORKSHOP-PC"));
}

/// The colours a piece of text and the picture left of it are drawn in.
fn meter_colors(h: &Harness<Vec<syscarta::model::Field>>, label: &str) -> Vec<egui::Color32> {
    let area = h.get_by_label_contains(label).rect();
    let mut found = Vec::new();
    for s in &h.output().shapes {
        if !area
            .expand(1.0)
            .contains_rect(s.shape.visual_bounding_rect())
        {
            continue;
        }
        match &s.shape {
            egui::Shape::Text(t) => found.push(t.galley.job.sections[0].format.color),
            egui::Shape::Rect(r) => found.extend([r.fill, r.stroke.color]),
            egui::Shape::Path(p) => {
                if let egui::epaint::ColorMode::Solid(c) = p.stroke.color {
                    found.push(c);
                }
            }
            egui::Shape::LineSegment { stroke, .. } => found.push(stroke.color),
            egui::Shape::Circle(c) => found.extend([c.fill, c.stroke.color]),
            _ => {}
        }
    }
    found.retain(|c| *c != egui::Color32::TRANSPARENT);
    found
}

#[test]
fn a_thermometer_is_drawn_and_greyed_out_without_a_reading() {
    let show = |fields| window(1240.0, fields, |ui, f: &mut Vec<_>| load::show(ui, f));
    let (off, bar) = {
        let p = if egui::Context::default().style().visuals.dark_mode {
            &theme::DARK
        } else {
            &theme::LIGHT
        };
        (p.off, p.bar)
    };
    let on = meter_colors(&show(report().live_status), "Processor temperature");
    assert!(on.contains(&bar) && !on.contains(&off), "{on:?}");
    let missing = normalize::load_fields(&LoadFacts::all_missing(MissingReason::NotSupported, "s"));
    let grey = meter_colors(&show(missing), "Processor temperature");
    assert!(grey.len() > 3, "picture and both texts: {grey:?}");
    assert!(grey.iter().all(|c| *c == off), "{grey:?}");
}
