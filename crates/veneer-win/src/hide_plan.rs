//! The pure half of hiding the Windows taskbar (see `taskbar_hide`): the note that remembers
//! what to give back, which windows count as a taskbar, and when a restored one is stuck. No
//! Windows calls, so its tests run everywhere.

/// `ABM_GETSTATE` bit: the taskbar auto-hides.
pub const AUTOHIDE: u32 = 1;
/// `ABM_GETSTATE` bit: the taskbar stays on top.
pub const ALWAYS_ON_TOP: u32 = 2;

/// The note file: the original `ABM_GETSTATE` value as decimal text.
pub fn encode(state: u32) -> String {
    state.to_string()
}

/// `None` for anything that is not a number made of the two `ABS_*` bits.
pub fn decode(text: &str) -> Option<u32> {
    text.trim()
        .parse::<u32>()
        .ok()
        .filter(|state| state & !(AUTOHIDE | ALWAYS_ON_TOP) == 0)
}

/// What to set the taskbar back to: the noted value, or always-on-top (the Windows default)
/// when the note cannot be read.
pub fn restore_state(note: Option<u32>) -> u32 {
    note.unwrap_or(ALWAYS_ON_TOP)
}

pub fn is_taskbar_class(class: &str) -> bool {
    class == "Shell_TrayWnd" || class == "Shell_SecondaryTrayWnd"
}

/// Whether a process image path is Explorer. Splits on both separators by hand, so the tests
/// mean the same on every platform.
pub fn is_explorer(path: &str) -> bool {
    path.rsplit(['\\', '/'])
        .next()
        .is_some_and(|name| name.eq_ignore_ascii_case("explorer.exe"))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rect {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

impl Rect {
    fn area(self) -> i64 {
        i64::from((self.right - self.left).max(0)) * i64::from((self.bottom - self.top).max(0))
    }

    fn overlap(self, other: Rect) -> Rect {
        Rect {
            left: self.left.max(other.left),
            top: self.top.max(other.top),
            right: self.right.min(other.right),
            bottom: self.bottom.min(other.bottom),
        }
    }

    fn contains(self, (x, y): (i32, i32)) -> bool {
        x >= self.left && x < self.right && y >= self.top && y < self.bottom
    }
}

/// What is known about one taskbar after it was given back.
#[derive(Clone, Copy, Debug)]
pub struct BarView {
    /// `ABM_GETSTATE` now.
    pub state: u32,
    pub note_present: bool,
    pub visible: bool,
    pub bar: Rect,
    pub monitor: Rect,
    pub cursor: (i32, i32),
}

/// An auto-hide taskbar that came back and stays in view: it should have slid out, but more
/// than half of it is on its monitor and the pointer is not holding it there.
pub fn looks_stuck(v: BarView) -> bool {
    v.state & AUTOHIDE != 0
        && !v.note_present
        && v.visible
        && v.bar.overlap(v.monitor).area() * 2 > v.bar.area()
        && !v.bar.contains(v.cursor)
}

/// One time the taskbar showed itself while it was meant to be hidden.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReShow {
    /// Since hiding started.
    pub at_ms: u64,
    pub class: String,
    /// How long it took to be invisible again; `None` if it was not seen to hide.
    pub hidden_after_ms: Option<u64>,
}

impl ReShow {
    pub fn line(&self) -> String {
        let after = match self.hidden_after_ms {
            Some(ms) => format!("hidden again after {ms} ms"),
            None => "not seen to hide again".to_string(),
        };
        format!(
            "+{}.{:03} s {}: {after}",
            self.at_ms / 1000,
            self.at_ms % 1000,
            self.class
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn note_round_trips() {
        for state in 0..=3 {
            assert_eq!(decode(&encode(state)), Some(state));
        }
        assert_eq!(decode(" 2\r\n"), Some(2));
    }

    #[test]
    fn note_rejects_garbage_and_unknown_bits() {
        for text in ["", "abc", "-1", "1.5", "4", "7", "4294967296", "1 2"] {
            assert_eq!(decode(text), None, "{text:?}");
        }
    }

    #[test]
    fn restore_falls_back_to_always_on_top() {
        assert_eq!(restore_state(Some(0)), 0);
        assert_eq!(restore_state(Some(3)), 3);
        assert_eq!(restore_state(None), ALWAYS_ON_TOP);
    }

    #[test]
    fn taskbar_classes_are_exact() {
        assert!(is_taskbar_class("Shell_TrayWnd"));
        assert!(is_taskbar_class("Shell_SecondaryTrayWnd"));
        assert!(!is_taskbar_class("shell_traywnd"));
        assert!(!is_taskbar_class("Shell_TrayWnd2"));
        assert!(!is_taskbar_class(""));
    }

    #[test]
    fn only_explorer_exe_is_explorer() {
        assert!(is_explorer(r"C:\Windows\explorer.exe"));
        assert!(is_explorer("C:/Windows/Explorer.EXE"));
        assert!(is_explorer("explorer.exe"));
        assert!(!is_explorer(r"C:\Tools\myexplorer.exe"));
        assert!(!is_explorer(r"C:\explorer.exe\other.exe"));
        assert!(!is_explorer(""));
    }

    fn stuck() -> BarView {
        BarView {
            state: AUTOHIDE,
            note_present: false,
            visible: true,
            bar: Rect {
                left: 0,
                top: 1032,
                right: 1920,
                bottom: 1080,
            },
            monitor: Rect {
                left: 0,
                top: 0,
                right: 1920,
                bottom: 1080,
            },
            cursor: (500, 500),
        }
    }

    #[test]
    fn stuck_bar_is_recognised() {
        assert!(looks_stuck(stuck()));
    }

    #[test]
    fn not_stuck() {
        let v = stuck();
        assert!(!looks_stuck(BarView {
            state: ALWAYS_ON_TOP,
            ..v
        }));
        assert!(!looks_stuck(BarView {
            note_present: true,
            ..v
        }));
        assert!(!looks_stuck(BarView {
            visible: false,
            ..v
        }));
        // Slid out: two pixels left on screen.
        let slid = Rect {
            top: 1078,
            bottom: 1126,
            ..v.bar
        };
        assert!(!looks_stuck(BarView { bar: slid, ..v }));
        assert!(!looks_stuck(BarView {
            cursor: (500, 1050),
            ..v
        }));
    }

    #[test]
    fn reshow_lines() {
        let mut r = ReShow {
            at_ms: 12_045,
            class: "Shell_TrayWnd".to_string(),
            hidden_after_ms: Some(31),
        };
        assert_eq!(
            r.line(),
            "+12.045 s Shell_TrayWnd: hidden again after 31 ms"
        );
        r.hidden_after_ms = None;
        assert_eq!(r.line(), "+12.045 s Shell_TrayWnd: not seen to hide again");
    }
}
