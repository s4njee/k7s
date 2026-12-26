//! Log templates and bounded frequency accounting for the visible buffer.

use std::collections::{hash_map::DefaultHasher, HashMap};
use std::hash::{Hash, Hasher};
use std::sync::OnceLock;

use regex::Regex;

const RARE_MAX: usize = 3;

/// Short local identifier for the normalized line. Raw log text remains the
/// source for display and export. The identifier only compares live templates.
pub fn pattern_id(message: &str) -> String {
    static VALUES: OnceLock<Regex> = OnceLock::new();
    let values = VALUES.get_or_init(|| {
        Regex::new(
            r"(?ix)
            \b\d{4}-\d{2}-\d{2}[T\x20]\d{2}:\d{2}:\d{2}(?:[.,]\d+)?(?:Z|[+-]\d{2}:?\d{2})?
            |\b[[:xdigit:]]{8}-(?:[[:xdigit:]]{4}-){3}[[:xdigit:]]{12}\b
            |\b(?:\d{1,3}\.){3}\d{1,3}\b
            |\b(?:[[:xdigit:]]{1,4}:){2,}[[:xdigit:]:]*
            |(?:[[:xdigit:]]{1,4})?::[[:xdigit:]:]*
            |[+-]?(?:0x[[:xdigit:]]+|\d+(?:\.\d+)?(?:e[+-]?\d+)?)
        ",
        )
        .expect("valid log template pattern")
    });
    let normalized = values.replace_all(message.trim(), "<value>");
    let mut digest = DefaultHasher::new();
    normalized.hash(&mut digest);
    format!("{:016x}", digest.finish())
}

/// Counts templates in the same window as the log reader. A busy stream of
/// unique lines provides no common baseline, so no line is called an anomaly.
#[derive(Default)]
pub struct PatternCounts {
    frequencies: HashMap<String, usize>,
    common: usize,
}

impl PatternCounts {
    pub fn add(&mut self, key: &str) {
        let count = self.frequencies.entry(key.to_owned()).or_default();
        *count += 1;
        if *count == RARE_MAX + 1 {
            self.common += 1;
        }
    }

    pub fn remove(&mut self, key: &str) {
        let Some(count) = self.frequencies.get_mut(key) else {
            return;
        };
        if *count == RARE_MAX + 1 {
            self.common -= 1;
        }
        *count -= 1;
        if *count == 0 {
            self.frequencies.remove(key);
        }
    }

    pub fn is_anomaly(&self, key: &str) -> bool {
        self.common > 0
            && self
                .frequencies
                .get(key)
                .is_some_and(|count| *count <= RARE_MAX)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recognizes_numbers_uuids_ip_addresses_and_timestamps() {
        let one = "2026-12-26T06:20:02Z request a1b2c3d4-1111-2222-3333-444444444444 from 10.0.0.1 / 2001:db8::10 in -95.6ms";
        let two = "2026-11-09T10:04:12.001+02:00 request ffffffff-eeee-dddd-cccc-bbbbbbbbbbbb from 172.16.2.71 / fe80::1 in 10ms";
        assert_eq!(pattern_id(one), pattern_id(two));
        assert_ne!(pattern_id(one), pattern_id("permission denied"));
    }

    #[test]
    fn flags_only_rare_templates_when_the_window_has_a_common_baseline() {
        let common = pattern_id("health check OK");
        let traces = [
            pattern_id("panic: connection error"),
            pattern_id("stack trace: read handler"),
        ];
        let mut window = PatternCounts::default();
        for (index, letter) in ('a'..='z').enumerate() {
            let key = pattern_id(&format!("unique event {letter}"));
            window.add(&key);
            assert!(!window.is_anomaly(&key), "unique event {index}");
        }
        let mut window = PatternCounts::default();
        for _ in 0..1000 {
            window.add(&common);
        }
        for trace in &traces {
            window.add(trace);
            assert!(window.is_anomaly(trace));
        }
        assert!(!window.is_anomaly(&common));
        for _ in 0..997 {
            window.remove(&common);
        }
        assert!(traces.iter().all(|trace| !window.is_anomaly(trace)));
    }
}
