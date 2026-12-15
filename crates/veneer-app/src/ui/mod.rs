mod inspector;
mod sheets;
mod stage;
mod view;
mod widgets;

pub use inspector::cursor_spec_for;
pub use stage::mock_screen;

#[cfg(test)]
mod tests {
    use super::sheets::key_label;
    use crate::i18n::{Lang, has};

    #[test]
    fn every_listed_setting_has_a_name() {
        for p in veneer_core::presets::builtin() {
            for (key, _) in veneer_core::look_values(&p.look) {
                if let Some(label) = key_label(key) {
                    assert!(has(Lang::En, label), "{label}");
                    assert!(has(Lang::Vi, label), "{label}");
                }
            }
        }
    }
}
