//! Tiny hand-written i18n: flat `key = "text"` TOML files, `{name}` placeholders, and a fallback
//! chain Vietnamese -> English -> the key itself.

use std::borrow::Cow;
use std::collections::HashMap;
use std::sync::LazyLock;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Lang {
    En,
    Vi,
}

type Table = HashMap<String, String>;

static EN: LazyLock<Table> = LazyLock::new(|| parse("en", include_str!("../locales/en.toml")));
static VI: LazyLock<Table> = LazyLock::new(|| parse("vi", include_str!("../locales/vi.toml")));

fn parse(name: &str, src: &str) -> Table {
    toml::from_str(src).unwrap_or_else(|e| panic!("locale {name}: {e}"))
}

impl Lang {
    pub fn code(self) -> &'static str {
        match self {
            Lang::En => "en",
            Lang::Vi => "vi",
        }
    }

    pub fn from_code(code: &str) -> Option<Lang> {
        match code {
            "en" => Some(Lang::En),
            "vi" => Some(Lang::Vi),
            _ => None,
        }
    }

    /// Vietnamese when the system UI language starts with "vi", English otherwise.
    pub fn detect() -> Lang {
        match sys_locale::get_locale() {
            Some(l) if l.to_ascii_lowercase().starts_with("vi") => Lang::Vi,
            _ => Lang::En,
        }
    }

    fn table(self) -> &'static Table {
        match self {
            Lang::En => &EN,
            Lang::Vi => &VI,
        }
    }
}

/// Looks `key` up in `lang`, falls back to English, then to the key itself.
pub fn t(lang: Lang, key: &str) -> Cow<'static, str> {
    lookup(lang, key).map_or_else(|| Cow::Owned(key.to_string()), Cow::Borrowed)
}

pub fn has(lang: Lang, key: &str) -> bool {
    lookup(lang, key).is_some()
}

fn lookup(lang: Lang, key: &str) -> Option<&'static str> {
    lang.table()
        .get(key)
        .or_else(|| EN.get(key))
        .map(String::as_str)
}

/// `t` plus `{name}` substitution from `args`.
pub fn tf(lang: Lang, key: &str, args: &[(&str, &str)]) -> String {
    let mut out = t(lang, key).into_owned();
    for (name, value) in args {
        out = out.replace(&format!("{{{name}}}"), value);
    }
    out
}

#[cfg(test)]
fn placeholders(text: &str) -> Vec<String> {
    let mut found = Vec::new();
    let mut rest = text;
    while let Some(start) = rest.find('{') {
        let Some(len) = rest[start..].find('}') else {
            break;
        };
        found.push(rest[start + 1..start + len].to_string());
        rest = &rest[start + len + 1..];
    }
    found.sort();
    found
}

#[cfg(test)]
mod tests {
    use super::*;
    use veneer_core::ApplyItemKind;

    #[test]
    fn locales_have_identical_keys() {
        let mut en: Vec<_> = EN.keys().collect();
        let mut vi: Vec<_> = VI.keys().collect();
        en.sort();
        vi.sort();
        assert_eq!(en, vi);
    }

    #[test]
    fn placeholders_match() {
        for (key, en) in EN.iter() {
            let vi = &VI[key];
            assert_eq!(placeholders(en), placeholders(vi), "placeholders of {key}");
        }
    }

    #[test]
    fn no_empty_translations() {
        assert!(EN.values().chain(VI.values()).all(|v| !v.trim().is_empty()));
    }

    #[test]
    fn core_keys_are_translated() {
        for kind in ApplyItemKind::ALL {
            assert!(has(Lang::En, kind.key()), "{}", kind.key());
        }
        for key in [
            veneer_core::Reason::WALLPAPER_MISSING,
            veneer_core::Reason::NOTHING_TO_RESTORE,
            veneer_core::Reason::ERROR,
            veneer_core::Reason::LOCKED,
            veneer_core::Reason::PROTECTED,
            veneer_core::Reason::SNAPSHOT_LOST,
            veneer_core::Reason::WALLPAPER_SLIDESHOW,
            veneer_core::Reason::HIGH_CONTRAST,
        ] {
            assert!(has(Lang::En, key), "{key}");
        }
        for p in veneer_core::presets::builtin() {
            assert!(
                has(Lang::En, &format!("preset.{}.tagline", p.id)),
                "{}",
                p.id
            );
        }
    }

    #[test]
    fn fallback_and_format() {
        assert_eq!(t(Lang::Vi, "ui.apply"), "Áp dụng");
        assert_eq!(t(Lang::En, "no.such.key"), "no.such.key");
        assert_eq!(
            tf(Lang::En, "ui.report.applied", &[("name", "Zen")]),
            "Applied Zen"
        );
        assert_eq!(Lang::from_code("vi"), Some(Lang::Vi));
        assert_eq!(Lang::from_code("fr"), None);
    }
}
