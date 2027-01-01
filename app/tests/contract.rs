//! Runs every probe on this computer. Failures name the field and never its
//! value, so a log cannot leak anything.

use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};
use syscarta::facts::*;
use syscarta::model::{Section, Unit};
use syscarta::normalize;
use syscarta::platforms;
use syscarta::scan::ProbeContext;

fn collected() -> &'static Vec<(SectionId, Facts)> {
    static FACTS: OnceLock<Vec<(SectionId, Facts)>> = OnceLock::new();
    FACTS.get_or_init(|| {
        std::thread::scope(|s| {
            let running: Vec<_> = platforms::probes()
                .into_iter()
                .map(|p| {
                    s.spawn(move || {
                        let ctx = ProbeContext {
                            deadline: Instant::now() + Duration::from_secs(20),
                            cancelled: Arc::default(),
                        };
                        (p.id(), p.collect(&ctx))
                    })
                })
                .collect();
            running.into_iter().map(|t| t.join().unwrap()).collect()
        })
    })
}

fn sections() -> Vec<Section> {
    collected()
        .iter()
        .map(|(_, f)| normalize::section(f))
        .collect()
}

#[test]
fn every_section_has_one_probe_that_answers_for_itself() {
    let mut ids: Vec<_> = collected().iter().map(|(id, _)| *id).collect();
    for (id, facts) in collected() {
        assert_eq!(*id, facts.id());
    }
    ids.sort_by_key(|id| id.as_str());
    let mut all = SectionId::ALL.to_vec();
    all.sort_by_key(|id| id.as_str());
    assert_eq!(ids, all);
}

#[test]
fn every_value_has_a_source_and_every_gap_a_reason() {
    for s in sections() {
        for (i, f) in s
            .items
            .iter()
            .flat_map(|i| i.fields.iter().map(move |f| (i, f)))
        {
            let name = format!("{}/{}/{}", s.id, i.key, f.key);
            assert!(!f.source.is_empty(), "{name} has no source");
            assert!(
                f.value.is_some() != f.missing.is_some(),
                "{name} is unclear"
            );
            assert!(
                f.value.as_ref().is_none_or(|v| !v.trim().is_empty()),
                "{name} is blank"
            );
        }
    }
}

#[test]
fn sizes_and_counts_are_above_zero() {
    for s in sections() {
        for (i, f) in s
            .items
            .iter()
            .flat_map(|i| i.fields.iter().map(move |f| (i, f)))
        {
            let Some(q) = f.quantity else { continue };
            // A volume really can be full.
            if matches!(q.unit, Unit::Bytes | Unit::Count | Unit::Hertz) && f.key != "free" {
                assert!(q.amount > 0.0, "{}/{}/{} is zero", s.id, i.key, f.key);
            }
        }
    }
}

#[test]
fn item_keys_are_unique() {
    for s in sections() {
        let mut seen = std::collections::BTreeSet::new();
        for i in &s.items {
            assert!(seen.insert(&i.key), "{} repeats an item key", s.id);
        }
    }
}

#[test]
fn this_computer_has_a_processor_memory_and_system() {
    for id in ["cpu", "memory", "os"] {
        let all = sections();
        let s = all.iter().find(|s| s.id == id).unwrap();
        assert_ne!(s.headline, "Not available", "{id} was not read");
    }
}
