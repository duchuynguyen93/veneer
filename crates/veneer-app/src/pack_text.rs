//! Words for `.veneer` import/export problems. The core keeps English `Display` text for logs
//! and the CLI; the window shows these, in the language the user picked.

use veneer_core::packs::{PackError, PackWarning};

use crate::i18n::{Lang, t, tf};

/// A pack field name as the user sees it (`author` -> "author name").
fn field(lang: Lang, field: &str) -> String {
    let key = format!("pack.field.{field}");
    if crate::i18n::has(lang, &key) {
        t(lang, &key).into_owned()
    } else {
        field.to_string()
    }
}

/// The core's reason texts ("is too long", ...) as locale keys.
fn reason(lang: Lang, reason: &str) -> String {
    let key = match reason {
        "is too long" => "pack.reason.too_long",
        "contains control characters" => "pack.reason.control_chars",
        "is empty" => "pack.reason.empty",
        other => return other.to_string(),
    };
    t(lang, key).into_owned()
}

pub fn error_text(lang: Lang, e: &PackError) -> String {
    match e {
        PackError::Io(err) => tf(lang, "pack.err.io", &[("detail", &err.to_string())]),
        PackError::NotAPack(d) => tf(lang, "pack.err.not_a_pack", &[("detail", d)]),
        PackError::FileTooLarge => t(lang, "pack.err.file_too_large").into_owned(),
        PackError::TooManyEntries => t(lang, "pack.err.too_many_entries").into_owned(),
        PackError::MissingTheme => t(lang, "pack.err.missing_theme").into_owned(),
        PackError::EntryTooLarge { name } => {
            tf(lang, "pack.err.entry_too_large", &[("name", name)])
        }
        PackError::BadTheme(d) => tf(lang, "pack.err.bad_theme", &[("detail", d)]),
        PackError::FormatTooNew(n) => tf(
            lang,
            "pack.err.format_too_new",
            &[("format", &n.to_string())],
        ),
        PackError::BadField {
            field: f,
            reason: r,
        } => tf(
            lang,
            "pack.err.bad_field",
            &[("field", &field(lang, f)), ("reason", &reason(lang, r))],
        ),
        PackError::BadWallpaperPath(p) => tf(lang, "pack.err.bad_wallpaper_path", &[("path", p)]),
        PackError::MissingImage(n) => tf(lang, "pack.err.missing_image", &[("name", n)]),
        PackError::BadImage(d) => tf(lang, "pack.err.bad_image", &[("detail", d)]),
        PackError::NotImported(id) => tf(lang, "pack.err.not_imported", &[("id", id)]),
        PackError::NoFreeId => t(lang, "pack.err.no_free_id").into_owned(),
        PackError::Write(d) => tf(lang, "pack.err.write", &[("detail", d)]),
        PackError::Store(err) => tf(lang, "pack.err.store", &[("detail", &err.to_string())]),
    }
}

pub fn warning_text(lang: Lang, w: &PackWarning) -> String {
    match w {
        PackWarning::SkippedEntry(n) => tf(lang, "pack.warn.skipped_entry", &[("name", n)]),
        PackWarning::DuplicateEntry(n) => tf(lang, "pack.warn.duplicate_entry", &[("name", n)]),
        PackWarning::UnusedImage(n) => tf(lang, "pack.warn.unused_image", &[("name", n)]),
        PackWarning::IdChanged { from, to } => {
            tf(lang, "pack.warn.id_changed", &[("from", from), ("to", to)])
        }
        PackWarning::WallpaperDropped(d) => {
            tf(lang, "pack.warn.wallpaper_dropped", &[("detail", d)])
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use veneer_core::CoreError;

    fn every_error() -> Vec<PackError> {
        vec![
            PackError::Io(std::io::Error::other("disk")),
            PackError::NotAPack("zip".into()),
            PackError::FileTooLarge,
            PackError::TooManyEntries,
            PackError::MissingTheme,
            PackError::EntryTooLarge { name: "x".into() },
            PackError::BadTheme("toml".into()),
            PackError::FormatTooNew(2),
            PackError::BadField {
                field: "author",
                reason: "is too long",
            },
            PackError::BadField {
                field: "name",
                reason: "is empty",
            },
            PackError::BadField {
                field: "tagline",
                reason: "contains control characters",
            },
            PackError::BadWallpaperPath("../x".into()),
            PackError::MissingImage("wallpaper.png".into()),
            PackError::BadImage("png".into()),
            PackError::NotImported("x".into()),
            PackError::NoFreeId,
            PackError::Write("w".into()),
            PackError::Store(CoreError::SnapshotLost),
        ]
    }

    #[test]
    fn every_error_and_warning_has_text_without_raw_keys_or_placeholders() {
        for lang in [Lang::En, Lang::Vi] {
            let mut texts: Vec<String> =
                every_error().iter().map(|e| error_text(lang, e)).collect();
            texts.extend(
                [
                    PackWarning::SkippedEntry("a".into()),
                    PackWarning::DuplicateEntry("a".into()),
                    PackWarning::UnusedImage("a".into()),
                    PackWarning::IdChanged {
                        from: "a".into(),
                        to: "b".into(),
                    },
                    PackWarning::WallpaperDropped("a".into()),
                ]
                .iter()
                .map(|w| warning_text(lang, w)),
            );
            for text in texts {
                assert!(
                    !text.contains("pack.") && !text.contains('{'),
                    "{lang:?}: {text}"
                );
            }
        }
    }

    #[test]
    fn vietnamese_errors_are_not_the_english_display() {
        for e in every_error() {
            let vi = error_text(Lang::Vi, &e);
            let en_display = e.to_string();
            assert_ne!(vi, en_display, "{e:?}");
        }
        assert_eq!(
            error_text(Lang::Vi, &PackError::FormatTooNew(2)),
            "Theme này được làm bằng bản Veneer mới hơn (định dạng 2). Hãy cập nhật Veneer để nhập."
        );
        assert!(
            error_text(
                Lang::Vi,
                &PackError::BadField {
                    field: "author",
                    reason: "is too long"
                }
            )
            .contains("tên tác giả")
        );
    }
}
