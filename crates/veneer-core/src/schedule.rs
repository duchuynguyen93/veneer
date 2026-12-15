//! The light/dark schedule: which preset is wanted at what time of day. Pure time math, so it is
//! testable anywhere; the agent supplies the local time (`GetLocalTime`) and arms the timer.

use std::time::Duration;

use serde::{Deserialize, Serialize};

const DAY_SECS: u32 = 24 * 3600;

/// Which of the two presets of a [`Schedule`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Slot {
    Light,
    Dark,
}

/// A wall-clock time of day.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LocalTime {
    pub hour: u8,
    pub minute: u8,
    pub second: u8,
}

impl LocalTime {
    pub fn new(hour: u8, minute: u8, second: u8) -> LocalTime {
        LocalTime {
            hour,
            minute,
            second,
        }
    }

    fn secs(self) -> u32 {
        u32::from(self.hour.min(23)) * 3600
            + u32::from(self.minute.min(59)) * 60
            + u32::from(self.second.min(59))
    }
}

/// Parses `"HH:MM"` (24 hours, one or two digits for the hour) into seconds since midnight.
pub fn parse_hhmm(text: &str) -> Option<u32> {
    let (h, m) = text.trim().split_once(':')?;
    let ok = |s: &str, len: std::ops::RangeInclusive<usize>| {
        len.contains(&s.len()) && s.bytes().all(|b| b.is_ascii_digit())
    };
    if !ok(h, 1..=2) || !ok(m, 2..=2) {
        return None;
    }
    let (h, m): (u32, u32) = (h.parse().ok()?, m.parse().ok()?);
    (h < 24 && m < 60).then_some(h * 3600 + m * 60)
}

/// `HH:MM` text of a valid time, `None` for anything [`parse_hhmm`] rejects.
pub fn normalize_hhmm(text: &str) -> Option<String> {
    let s = parse_hhmm(text)?;
    Some(format!("{:02}:{:02}", s / 3600, s % 3600 / 60))
}

/// Switch to `light` at `light_at` and to `dark` at `dark_at`, every day.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Schedule {
    pub enabled: bool,
    /// Preset id used from `light_at` until `dark_at`.
    pub light: String,
    /// Preset id used from `dark_at` until `light_at`.
    pub dark: String,
    pub light_at: String,
    pub dark_at: String,
}

impl Default for Schedule {
    fn default() -> Self {
        Schedule {
            enabled: false,
            light: String::new(),
            dark: String::new(),
            light_at: "07:00".into(),
            dark_at: "19:00".into(),
        }
    }
}

impl Schedule {
    /// Both times as seconds since midnight; `None` when either text is not `HH:MM`.
    fn boundaries(&self) -> Option<(u32, u32)> {
        Some((parse_hhmm(&self.light_at)?, parse_hhmm(&self.dark_at)?))
    }

    /// The preset id of `slot`.
    pub fn preset_for(&self, slot: Slot) -> &str {
        match slot {
            Slot::Light => &self.light,
            Slot::Dark => &self.dark,
        }
    }

    /// Whether the agent has anything to do for this schedule.
    pub fn is_active(&self) -> bool {
        self.enabled && self.boundaries().is_some()
    }
}

/// The slot in force at `now`. Light holds from `light_at` up to (not including) `dark_at`,
/// wrapping past midnight when `light_at > dark_at`. Equal times never switch: always light.
/// `None` when a time of the schedule is not valid `HH:MM`.
pub fn active_at(schedule: &Schedule, now: LocalTime) -> Option<Slot> {
    let (light, dark) = schedule.boundaries()?;
    if light == dark {
        return Some(Slot::Light);
    }
    let since_light = (now.secs() + DAY_SECS - light) % DAY_SECS;
    let light_span = (dark + DAY_SECS - light) % DAY_SECS;
    Some(if since_light < light_span {
        Slot::Light
    } else {
        Slot::Dark
    })
}

/// How long until the slot changes. Never zero: on a boundary the next one is meant. With equal
/// times there is no change, so this is a day (the agent just looks again).
pub fn next_switch(schedule: &Schedule, now: LocalTime) -> Option<Duration> {
    let (light, dark) = schedule.boundaries()?;
    let until = |at: u32| match (at + DAY_SECS - now.secs()) % DAY_SECS {
        0 => DAY_SECS,
        n => n,
    };
    let secs = if light == dark {
        DAY_SECS
    } else {
        until(light).min(until(dark))
    };
    Some(Duration::from_secs(u64::from(secs)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sched(light_at: &str, dark_at: &str) -> Schedule {
        Schedule {
            enabled: true,
            light: "paper".into(),
            dark: "nordic".into(),
            light_at: light_at.into(),
            dark_at: dark_at.into(),
        }
    }

    fn at(h: u8, m: u8) -> LocalTime {
        LocalTime::new(h, m, 0)
    }

    #[test]
    fn parses_only_valid_times() {
        assert_eq!(parse_hhmm("07:30"), Some(7 * 3600 + 30 * 60));
        assert_eq!(parse_hhmm(" 7:05 "), Some(7 * 3600 + 5 * 60));
        assert_eq!(parse_hhmm("00:00"), Some(0));
        assert_eq!(parse_hhmm("23:59"), Some(23 * 3600 + 59 * 60));
        for bad in [
            "", "24:00", "12:60", "7", "7:5", "ab:cd", "12:30:00", "-1:00", "+7:00",
        ] {
            assert_eq!(parse_hhmm(bad), None, "{bad:?}");
        }
        assert_eq!(normalize_hhmm("7:05").as_deref(), Some("07:05"));
        assert_eq!(normalize_hhmm("25:00"), None);
    }

    #[test]
    fn day_schedule() {
        let s = sched("07:00", "19:00");
        assert_eq!(active_at(&s, at(6, 59)), Some(Slot::Dark));
        assert_eq!(active_at(&s, at(7, 0)), Some(Slot::Light));
        assert_eq!(active_at(&s, at(12, 0)), Some(Slot::Light));
        assert_eq!(active_at(&s, at(18, 59)), Some(Slot::Light));
        assert_eq!(active_at(&s, at(19, 0)), Some(Slot::Dark));
        assert_eq!(active_at(&s, at(23, 59)), Some(Slot::Dark));
        assert_eq!(active_at(&s, at(0, 0)), Some(Slot::Dark));
    }

    #[test]
    fn light_after_dark_wraps_midnight() {
        // Light from 20:00 to 06:00 (a night owl).
        let s = sched("20:00", "06:00");
        assert_eq!(active_at(&s, at(19, 59)), Some(Slot::Dark));
        assert_eq!(active_at(&s, at(20, 0)), Some(Slot::Light));
        assert_eq!(active_at(&s, at(0, 0)), Some(Slot::Light));
        assert_eq!(active_at(&s, at(5, 59)), Some(Slot::Light));
        assert_eq!(active_at(&s, at(6, 0)), Some(Slot::Dark));
        assert_eq!(active_at(&s, at(12, 0)), Some(Slot::Dark));
        assert_eq!(
            next_switch(&s, at(5, 0)),
            Some(Duration::from_secs(3600)),
            "dark at 06:00"
        );
        assert_eq!(
            next_switch(&s, at(23, 0)),
            Some(Duration::from_secs(7 * 3600)),
            "dark at 06:00, past midnight"
        );
    }

    #[test]
    fn equal_times_never_switch() {
        let s = sched("08:00", "08:00");
        for h in [0, 7, 8, 9, 23] {
            assert_eq!(active_at(&s, at(h, 0)), Some(Slot::Light));
        }
        assert_eq!(next_switch(&s, at(8, 0)), Some(Duration::from_secs(86_400)));
        assert_eq!(next_switch(&s, at(3, 0)), Some(Duration::from_secs(86_400)));
    }

    #[test]
    fn next_switch_counts_to_the_nearest_boundary() {
        let s = sched("07:00", "19:00");
        assert_eq!(next_switch(&s, at(6, 0)), Some(Duration::from_secs(3600)));
        assert_eq!(
            next_switch(&s, LocalTime::new(18, 59, 30)),
            Some(Duration::from_secs(30))
        );
        assert_eq!(
            next_switch(&s, at(20, 0)),
            Some(Duration::from_secs(11 * 3600))
        );
    }

    #[test]
    fn next_switch_is_never_zero() {
        let s = sched("07:00", "19:00");
        // Exactly on a boundary: the following one, twelve hours on.
        assert_eq!(
            next_switch(&s, at(7, 0)),
            Some(Duration::from_secs(12 * 3600))
        );
        assert_eq!(
            next_switch(&s, at(19, 0)),
            Some(Duration::from_secs(12 * 3600))
        );
        for secs in (0..86_400).step_by(37) {
            let now = LocalTime::new(
                (secs / 3600) as u8,
                (secs % 3600 / 60) as u8,
                (secs % 60) as u8,
            );
            let d = next_switch(&s, now).unwrap();
            assert!(d > Duration::ZERO && d <= Duration::from_secs(86_400));
        }
    }

    #[test]
    fn invalid_times_give_nothing() {
        let s = sched("7am", "19:00");
        assert_eq!(active_at(&s, at(12, 0)), None);
        assert_eq!(next_switch(&s, at(12, 0)), None);
        assert!(!s.is_active());
        let off = Schedule {
            enabled: false,
            ..sched("07:00", "19:00")
        };
        assert!(!off.is_active());
    }

    #[test]
    fn preset_for_picks_the_slot() {
        let s = sched("07:00", "19:00");
        assert_eq!(s.preset_for(Slot::Light), "paper");
        assert_eq!(s.preset_for(Slot::Dark), "nordic");
    }
}
