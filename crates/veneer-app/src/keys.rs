//! Keyboard: actions and their bindings. The handlers live on `VeneerApp`.
//!
//! Enter, the arrows, 1/2/3 and Ctrl+Z only work in the `Veneer` context. While a text field is
//! open the root switches to `VeneerModal`, which has Escape only, so typing is never stolen.

use gpui_kit::*;

actions!(
    veneer,
    [
        ApplyNow, Dismiss, PrevPreset, NextPreset, Undo, TabLook, TabTaskbar, TabSystem
    ]
);

pub const CONTEXT: &str = "Veneer";
pub const MODAL_CONTEXT: &str = "VeneerModal";

pub fn bind(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("enter", ApplyNow, Some(CONTEXT)),
        KeyBinding::new("escape", Dismiss, Some(CONTEXT)),
        KeyBinding::new("escape", Dismiss, Some(MODAL_CONTEXT)),
        KeyBinding::new("up", PrevPreset, Some(CONTEXT)),
        KeyBinding::new("down", NextPreset, Some(CONTEXT)),
        KeyBinding::new("ctrl-z", Undo, Some(CONTEXT)),
        KeyBinding::new("cmd-z", Undo, Some(CONTEXT)),
        KeyBinding::new("1", TabLook, Some(CONTEXT)),
        KeyBinding::new("2", TabTaskbar, Some(CONTEXT)),
        KeyBinding::new("3", TabSystem, Some(CONTEXT)),
    ]);
}
