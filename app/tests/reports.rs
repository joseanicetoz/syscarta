//! What leaves the computer: hiding, the three formats, and saving.

use std::sync::OnceLock;
use syscarta::demo;
use syscarta::export::{render, save_atomic, Format};
use syscarta::model::{Field, InventoryReport, Sensitivity};
use syscarta::redact::{private_values, redacted, Hide, Pseudonyms};
use syscarta::scan;

const FORMATS: [Format; 3] = [Format::WebPage, Format::PlainText, Format::Json];
const SHOW_ALL: Hide = Hide {
    computer_name: false,
    serials: false,
    network: false,
};

fn report() -> InventoryReport {
    static REPORT: OnceLock<InventoryReport> = OnceLock::new();
    REPORT
        .get_or_init(|| scan::run_blocking(demo::source(), scan::SECTION_DEADLINE))
        .clone()
}

fn hidden(report: &InventoryReport, hide: &Hide) -> InventoryReport {
    redacted(report, hide, &mut Pseudonyms::new()).0
}

fn field<'a>(
    report: &'a mut InventoryReport,
    section: &str,
    item: &str,
    key: &str,
) -> &'a mut Field {
    let s = report
        .sections
        .iter_mut()
        .find(|s| s.id == section)
        .unwrap();
    let i = s.items.iter_mut().find(|i| i.key == item).unwrap();
    i.fields.iter_mut().find(|f| f.key == key).unwrap()
}

fn value(report: &InventoryReport, section: &str, item: &str, key: &str) -> String {
    field(&mut report.clone(), section, item, key)
        .value
        .clone()
        .unwrap()
}

fn all_values(report: &InventoryReport) -> Vec<String> {
    let items = report.sections.iter().flat_map(|s| &s.items);
    items
        .flat_map(|i| &i.fields)
        .filter_map(|f| f.value.clone())
        .collect()
}

#[test]
fn nothing_private_survives_in_any_format() {
    let original = report();
    let private = private_values(&original);
    assert!(private.len() >= 5, "the demo needs private values to hide");
    let safe = hidden(&original, &Hide::default());
    for format in FORMATS {
        let text = render(&safe, format).to_lowercase();
        for (kind, value) in &private {
            assert!(
                !text.contains(&value.to_lowercase()),
                "{kind:?} in {format:?}"
            );
        }
    }
}

#[test]
fn each_switch_hides_only_its_group() {
    let original = report();
    let group = |s: &Sensitivity| match s {
        Sensitivity::ComputerName => 0,
        Sensitivity::Serial => 1,
        _ => 2,
    };
    for on in 0..3 {
        let hide = Hide {
            computer_name: on == 0,
            serials: on == 1,
            network: on == 2,
        };
        let text = render(&hidden(&original, &hide), Format::Json);
        for (kind, value) in private_values(&original) {
            assert_eq!(text.contains(&value), group(&kind) != on, "{kind:?}");
        }
    }
}

#[test]
fn always_hidden_ignores_the_switches() {
    let mut r = report();
    let f = field(&mut r, "os", "os", "build");
    f.value = Some("INVENTED-UUID".into());
    f.sensitivity = Some(Sensitivity::AlwaysHidden);
    assert!(!render(&hidden(&r, &SHOW_ALL), Format::Json).contains("INVENTED-UUID"));
}

#[test]
fn names_are_stable_in_one_export_and_new_in_the_next() {
    let r = report();
    let name = |r: &InventoryReport| value(r, "os", "os", "computer_name");
    let mut names = Pseudonyms::new();
    let a = redacted(&r, &Hide::default(), &mut names).0;
    let b = redacted(&r, &Hide::default(), &mut names).0;
    assert_eq!(a, b);
    assert_eq!(a.identity.hostname, name(&a));
    let token = name(&a);
    let hex = token
        .strip_prefix("<host-")
        .unwrap()
        .strip_suffix('>')
        .unwrap();
    assert!(hex.len() == 6 && hex.chars().all(|c| c.is_ascii_hexdigit()));
    assert_ne!(token, name(&hidden(&r, &Hide::default())));
}

#[test]
fn ipv4_keeps_two_parts() {
    let safe = hidden(&report(), &Hide::default());
    assert_eq!(
        value(&safe, "network", "adapter-0", "address-0"),
        "192.168.x.x"
    );
    assert!(value(&safe, "network", "adapter-0", "address-1").starts_with("<ip-"));
    assert!(value(&safe, "network", "adapter-0", "mac").starts_with("<mac-"));
}

#[test]
fn a_private_value_inside_another_field_is_hidden_too() {
    let mut r = report();
    let name = r.identity.hostname.clone();
    let mac = value(&r, "network", "adapter-0", "mac");
    field(&mut r, "devices", "usb", "usb-0").value = Some(format!("{} dock", name.to_lowercase()));
    field(&mut r, "devices", "usb", "usb-1").value = Some(format!("id {}", mac.replace(':', "")));
    r.sections[3].items[0].title = format!("Disk of {name}");
    r.sections[3].gaps.push(format!("{name} refused."));
    let safe = hidden(&r, &Hide::default());
    let token = safe.identity.hostname.clone();
    assert_eq!(
        value(&safe, "devices", "usb", "usb-0"),
        format!("{token} dock")
    );
    let text = render(&safe, Format::Json).to_lowercase();
    assert!(!text.contains(&name.to_lowercase()));
    assert!(!text.contains(&mac.replace(':', "").to_lowercase()));
}

#[test]
fn a_short_name_is_only_replaced_as_a_whole_field() {
    let mut r = report();
    r.identity.hostname = "PC".into();
    field(&mut r, "os", "os", "computer_name").value = Some("PC".into());
    field(&mut r, "devices", "usb", "usb-0").value = Some("PC".into());
    field(&mut r, "devices", "usb", "usb-1").value = Some("PCI card".into());
    let safe = hidden(&r, &Hide::default());
    assert!(value(&safe, "devices", "usb", "usb-0").starts_with("<host-"));
    assert_eq!(value(&safe, "devices", "usb", "usb-1"), "PCI card");
}

#[test]
fn a_computer_called_host_does_not_break_its_own_replacement() {
    let mut r = report();
    r.identity.hostname = "host".into();
    field(&mut r, "os", "os", "computer_name").value = Some("host".into());
    let safe = hidden(&r, &Hide::default());
    assert_eq!(safe.identity.hostname.matches('<').count(), 1);
}

#[test]
fn ordinary_values_survive() {
    let original = report();
    let safe = hidden(&original, &Hide::default());
    let private: Vec<_> = private_values(&original)
        .into_iter()
        .map(|(_, v)| v)
        .collect();
    let kept = all_values(&safe);
    for v in all_values(&original) {
        assert!(private.contains(&v) || kept.contains(&v), "{v} was lost");
    }
    assert_eq!(hidden(&original, &SHOW_ALL), original);
}

#[test]
fn hidden_list_names_original_and_replacement() {
    let (safe, list) = redacted(&report(), &Hide::default(), &mut Pseudonyms::new());
    assert_eq!(list.len(), private_values(&report()).len());
    let name = list
        .iter()
        .find(|h| h.sensitivity == Sensitivity::ComputerName)
        .unwrap();
    assert_eq!(name.replacement, safe.identity.hostname);
}

#[test]
fn json_round_trips() {
    let r = report();
    let back: InventoryReport = serde_json::from_str(&render(&r, Format::Json)).unwrap();
    assert_eq!(back, r);
}

#[test]
fn html_escapes_values_and_loads_nothing() {
    let mut r = report();
    r.identity.hostname = "<script>alert(1)</script>".into();
    r.sections[0].headline = "\"><img src=x>".into();
    let html = render(&r, Format::WebPage);
    assert!(html.contains("&lt;script&gt;"));
    for bad in ["<script", "<img", "http://", "https://", "url(", "@import"] {
        assert!(!html.contains(bad), "{bad}");
    }
}

#[test]
fn every_format_includes_sources_and_gaps() {
    let r = report();
    for format in FORMATS {
        let text = render(&r, format);
        assert!(text.contains("/proc/cpuinfo"), "{format:?}");
        assert!(
            text.contains("Slots and modules need administrator access."),
            "{format:?}"
        );
    }
}

#[test]
fn load_is_labelled_with_the_scan_time() {
    let mut r = report();
    r.generated_at = "2027-01-01T09:42:00Z".into();
    for format in [Format::WebPage, Format::PlainText] {
        let text = render(&r, format);
        assert!(
            text.contains("At the time of the scan, 1 January 2027, 09:42 UTC"),
            "{format:?}"
        );
        assert!(text.contains("14%"), "{format:?}");
    }
}

fn folder(name: &str) -> std::path::PathBuf {
    let dir = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join(name);
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn names(dir: &std::path::Path) -> Vec<String> {
    let entries = std::fs::read_dir(dir).unwrap();
    entries
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .collect()
}

#[test]
fn saving_replaces_an_existing_file() {
    let dir = folder("replace");
    let path = dir.join("report.txt");
    save_atomic(&path, "old and longer").unwrap();
    save_atomic(&path, "new").unwrap();
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "new");
    assert_eq!(names(&dir), ["report.txt"]);
}

#[test]
fn a_failed_save_keeps_what_was_there() {
    // A folder in the way makes the last step fail on every system.
    let dir = folder("fail");
    let path = dir.join("report.txt");
    std::fs::create_dir(&path).unwrap();
    std::fs::write(path.join("old"), "old").unwrap();
    assert!(save_atomic(&path, "new").is_err());
    assert_eq!(std::fs::read_to_string(path.join("old")).unwrap(), "old");
    assert_eq!(names(&dir), ["report.txt"], "no half-written file is left");
    assert!(save_atomic(&dir.join("missing").join("report.txt"), "new").is_err());
}

#[test]
fn a_serial_that_is_also_the_computer_name_stays_hidden() {
    let mut r = report();
    r.identity.hostname = "TAG-99X1".into();
    field(&mut r, "os", "os", "computer_name").value = Some("TAG-99X1".into());
    let serial = field(&mut r, "storage", "drive-0", "serial");
    serial.value = Some("TAG-99X1".into());
    let kinds: Vec<_> = private_values(&r)
        .into_iter()
        .filter_map(|(kind, v)| (v == "TAG-99X1").then_some(kind))
        .collect();
    assert_eq!(kinds, [Sensitivity::ComputerName, Sensitivity::Serial]);
    for hide in [
        Hide {
            computer_name: false,
            ..Hide::default()
        },
        Hide {
            serials: false,
            ..Hide::default()
        },
    ] {
        let (copy, changed) = redacted(&r, &hide, &mut Pseudonyms::new());
        assert!(
            !render(&copy, Format::Json).contains("TAG-99X1"),
            "{hide:?}"
        );
        let same = changed.iter().filter(|h| h.original == "TAG-99X1");
        assert_eq!(same.count(), 1, "counted once");
    }
}

#[test]
fn the_account_name_is_hidden_whatever_the_choices() {
    let mut r = report();
    r.identity.usernames = vec!["jane".into()];
    field(&mut r, "devices", "audio", "audio-0").value = Some("Jane's AirPods, Janeway".into());
    assert!(!render(&r, Format::Json).contains("usernames"));
    for hide in [SHOW_ALL, Hide::default()] {
        let safe = hidden(&r, &hide);
        let shown = value(&safe, "devices", "audio", "audio-0");
        assert!(
            shown.starts_with("<id-") && shown.ends_with("'s AirPods, Janeway"),
            "{shown}"
        );
        assert!(safe.identity.usernames.is_empty());
    }
}

#[test]
fn a_computer_name_the_person_chose_to_show_is_whole() {
    let mut r = report();
    r.identity.hostname = "JANE-5CG77".into();
    r.identity.usernames = vec!["jane".into()];
    assert_eq!(hidden(&r, &SHOW_ALL).identity.hostname, "JANE-5CG77");
    // A hidden serial inside it still goes.
    field(&mut r, "storage", "drive-0", "serial").value = Some("5CG77".into());
    let hide = Hide {
        computer_name: false,
        ..Hide::default()
    };
    let name = hidden(&r, &hide).identity.hostname;
    assert!(name.starts_with("JANE-<serial-"), "{name}");
}
