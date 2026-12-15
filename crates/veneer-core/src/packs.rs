//! `.veneer` theme packs: a zip with `theme.toml` and an optional wallpaper image that anybody
//! can export from a preset and share. A pack comes from a stranger, so reading one is
//! hardened: size and entry limits measured on the bytes actually unpacked (never the header),
//! a whitelist of entry names (nothing is ever extracted by name), a decode test for the image,
//! bounded text and wallpaper parameters, and ids that are safe as Windows folder names.

use std::fs::{self, File};
use std::io::{self, BufReader, Cursor, Read, Write};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use thiserror::Error;
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipArchive, ZipWriter};

use crate::error::CoreError;
use crate::model::Preset;
use crate::presets;
use crate::store::Store;
use crate::wallpaper::WallpaperSpec;

/// Highest `format` this build reads.
pub const FORMAT: u32 = 1;
pub const MAX_FILE_BYTES: u64 = 40 * 1024 * 1024;
pub const MAX_ENTRIES: usize = 8;
pub const MAX_THEME_TOML_BYTES: u64 = 64 * 1024;
pub const MAX_IMAGE_BYTES: u64 = 32 * 1024 * 1024;
pub const MAX_IMAGE_SIDE: u32 = 8192;
pub const MAX_ID_LEN: usize = 32;
pub const MAX_NAME: usize = 40;
pub const MAX_TAGLINE: usize = 120;
pub const MAX_AUTHOR: usize = 60;
pub const MAX_VERSION: usize = 20;
pub const MAX_DESCRIPTION: usize = 300;
pub const MAX_LICENSE: usize = 40;

const THEME_ENTRY: &str = "theme.toml";
const IMAGE_ENTRIES: [&str; 3] = ["wallpaper.png", "wallpaper.jpg", "wallpaper.jpeg"];
const PACK_PREFIX: &str = "pack:";
/// Decoder allocation cap; an 8192 x 8192 RGBA image is 256 MiB.
const MAX_DECODE_ALLOC: u64 = 512 * 1024 * 1024;

/// What a pack says about itself (the top of `theme.toml`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PackMeta {
    pub format: u32,
    pub author: String,
    pub version: String,
    pub description: String,
    pub license: String,
}

impl PackMeta {
    /// Metadata for a new export.
    pub fn new(author: impl Into<String>) -> Self {
        PackMeta {
            format: FORMAT,
            author: author.into(),
            version: "1.0".to_string(),
            description: String::new(),
            license: String::new(),
        }
    }
}

/// The on-disk shape of `theme.toml`.
#[derive(Serialize, Deserialize)]
struct PackFile {
    format: u32,
    #[serde(default)]
    author: String,
    #[serde(default)]
    version: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    description: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    license: String,
    preset: Preset,
}

impl PackFile {
    fn new(meta: &PackMeta, preset: Preset) -> Self {
        PackFile {
            format: meta.format,
            author: meta.author.clone(),
            version: meta.version.clone(),
            description: meta.description.clone(),
            license: meta.license.clone(),
            preset,
        }
    }
}

#[derive(Debug, Error)]
pub enum PackError {
    #[error("I/O error: {0}")]
    Io(#[from] io::Error),
    #[error("not a valid .veneer file: {0}")]
    NotAPack(String),
    #[error("the file is larger than 40 MB")]
    FileTooLarge,
    #[error("the pack has more than 8 entries")]
    TooManyEntries,
    #[error("the pack has no theme.toml")]
    MissingTheme,
    #[error("{name} is too large once unpacked")]
    EntryTooLarge { name: String },
    #[error("theme.toml is not valid: {0}")]
    BadTheme(String),
    #[error("this theme was made by a newer Veneer (format {0}); update Veneer to import it")]
    FormatTooNew(u32),
    #[error("{field}: {reason}")]
    BadField {
        field: &'static str,
        reason: &'static str,
    },
    #[error("wallpaper path {0:?} is not allowed; a pack may only use pack:wallpaper.png or .jpg")]
    BadWallpaperPath(String),
    #[error("the wallpaper {0} is not in the pack")]
    MissingImage(String),
    #[error("the wallpaper image is damaged or too large: {0}")]
    BadImage(String),
    #[error("no imported theme {0:?}")]
    NotImported(String),
    #[error("could not find a free name for the theme")]
    NoFreeId,
    #[error("cannot write the pack: {0}")]
    Write(String),
    #[error(transparent)]
    Store(#[from] CoreError),
}

/// Something the importer or exporter left out or changed, shown to the user.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PackWarning {
    /// A pack entry that is not on the whitelist was ignored.
    SkippedEntry(String),
    DuplicateEntry(String),
    /// A whitelisted image that the theme does not use was ignored.
    UnusedImage(String),
    /// The id was already taken (or reserved) and was renamed.
    IdChanged {
        from: String,
        to: String,
    },
    /// Export: the wallpaper image could not go into the pack, a plain colour took its place.
    WallpaperDropped(String),
}

impl std::fmt::Display for PackWarning {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            PackWarning::SkippedEntry(n) => write!(f, "ignored entry {n}"),
            PackWarning::DuplicateEntry(n) => write!(f, "ignored duplicate entry {n}"),
            PackWarning::UnusedImage(n) => write!(f, "ignored unused image {n}"),
            PackWarning::IdChanged { from, to } => write!(f, "renamed {from} to {to}"),
            PackWarning::WallpaperDropped(why) => write!(f, "wallpaper left out: {why}"),
        }
    }
}

/// The result of a finished import.
#[derive(Clone, Debug, PartialEq)]
pub struct ImportedTheme {
    /// The id the theme was stored under (may differ from the one in the file).
    pub id: String,
    pub name: String,
    pub meta: PackMeta,
    pub warnings: Vec<PackWarning>,
}

/// What a pack contains, read without installing it (for the "Import theme X by Y?" question).
#[derive(Clone, Debug, PartialEq)]
pub struct PackSummary {
    pub name: String,
    pub meta: PackMeta,
}

struct Image {
    /// `png` or `jpg`, from the content, not from the entry name.
    ext: &'static str,
    bytes: Vec<u8>,
}

struct Parsed {
    meta: PackMeta,
    preset: Preset,
    image: Option<Image>,
    warnings: Vec<PackWarning>,
}

// ---------------------------------------------------------------------------------------------
// Ids

/// `[a-z0-9-]{1,32}`, never starting or ending with `-`; an unusable input gives `theme`.
pub fn normalize_id(raw: &str) -> String {
    let mut out = String::new();
    for c in raw.chars() {
        let c = c.to_ascii_lowercase();
        let c = if c.is_ascii_lowercase() || c.is_ascii_digit() {
            c
        } else {
            '-'
        };
        if c != '-' || !(out.is_empty() || out.ends_with('-')) {
            out.push(c);
        }
    }
    out.truncate(MAX_ID_LEN);
    let out = out.trim_end_matches('-');
    if out.is_empty() {
        "theme".to_string()
    } else {
        out.to_string()
    }
}

/// Windows device names (`con`, `com1`, ...) cannot be file or folder names.
fn is_reserved(id: &str) -> bool {
    matches!(id, "con" | "prn" | "aux" | "nul")
        || ["com", "lpt"].iter().any(|p| {
            id.strip_prefix(p)
                .is_some_and(|d| d.len() == 1 && d.as_bytes()[0].is_ascii_digit())
        })
}

/// `base`, then `base-2`, `base-3`, ..., all within the id length limit.
fn with_suffix(base: &str, n: u32) -> String {
    if n <= 1 {
        return base.to_string();
    }
    let suffix = format!("-{n}");
    let mut head = base.to_string();
    head.truncate(MAX_ID_LEN - suffix.len());
    format!("{}{suffix}", head.trim_end_matches('-'))
}

// ---------------------------------------------------------------------------------------------
// Validation

/// Invisible and bidirectional formatting characters: they can make a name read differently
/// from what it is (U+202E reverses what follows).
fn is_invisible(c: char) -> bool {
    matches!(
        c,
        '\u{061C}'
            | '\u{180E}'
            | '\u{200B}'..='\u{200F}'
            | '\u{202A}'..='\u{202E}'
            | '\u{2060}'..='\u{2064}'
            | '\u{2066}'..='\u{206F}'
            | '\u{FEFF}'
    )
}

/// Trims, then rejects control and invisible characters and too-long text.
fn clean(
    value: &str,
    field: &'static str,
    max: usize,
    allow_newline: bool,
) -> Result<String, PackError> {
    let v = value.trim();
    if v.chars().count() > max {
        return Err(PackError::BadField {
            field,
            reason: "is too long",
        });
    }
    if v.chars()
        .any(|c| (c.is_control() && !(allow_newline && c == '\n')) || is_invisible(c))
    {
        return Err(PackError::BadField {
            field,
            reason: "contains control characters",
        });
    }
    Ok(v.to_string())
}

/// Drops control and invisible characters and cuts to `max`; for text we write ourselves.
fn lossy(value: &str, max: usize) -> String {
    value
        .chars()
        .filter(|c| !c.is_control() && !is_invisible(*c))
        .take(max)
        .collect::<String>()
        .trim()
        .to_string()
}

/// Checks the text fields and bounds every number, for a preset that came from a file.
/// The wallpaper path is handled by the caller.
fn check_file(file: PackFile) -> Result<(PackMeta, Preset), PackError> {
    if file.format < 1 {
        return Err(PackError::BadTheme("format must be 1 or higher".into()));
    }
    if file.format > FORMAT {
        return Err(PackError::FormatTooNew(file.format));
    }
    let author = clean(&file.author, "author", MAX_AUTHOR, false)?;
    let meta = PackMeta {
        format: file.format,
        author: if author.is_empty() {
            "Unknown".to_string()
        } else {
            author
        },
        version: clean(&file.version, "version", MAX_VERSION, false)?,
        description: clean(&file.description, "description", MAX_DESCRIPTION, true)?,
        license: clean(&file.license, "license", MAX_LICENSE, false)?,
    };
    let mut preset = file.preset;
    preset.name = clean(&preset.name, "name", MAX_NAME, false)?;
    if preset.name.is_empty() {
        return Err(PackError::BadField {
            field: "name",
            reason: "is empty",
        });
    }
    preset.tagline = clean(&preset.tagline, "tagline", MAX_TAGLINE, false)?;
    preset.id = normalize_id(&preset.id);
    preset.tweaks = preset.tweaks.clamped();
    preset.shell.bar = preset.shell.bar.clamped();
    preset.look.wallpaper = preset.look.wallpaper.clamped();
    Ok((meta, preset))
}

/// Parses `theme.toml`. The format number is read first, so a newer pack gets the "update
/// Veneer" message instead of a complaint about fields this build does not know.
fn parse_theme(text: &str) -> Result<PackFile, PackError> {
    let table: toml::Table =
        toml::from_str(text).map_err(|e| PackError::BadTheme(e.to_string()))?;
    match table.get("format").and_then(toml::Value::as_integer) {
        Some(n) if n > i64::from(FORMAT) => {
            return Err(PackError::FormatTooNew(
                u32::try_from(n).unwrap_or(u32::MAX),
            ));
        }
        Some(n) if n >= 1 => {}
        _ => return Err(PackError::BadTheme("format must be 1 or higher".into())),
    }
    table
        .try_into()
        .map_err(|e: toml::de::Error| PackError::BadTheme(e.to_string()))
}

/// The entry name `pack:<name>` points to; only whitelisted image names pass.
fn pack_image_name(path: &str) -> Result<&str, PackError> {
    match path.strip_prefix(PACK_PREFIX) {
        Some(name) if IMAGE_ENTRIES.contains(&name) => Ok(name),
        _ => Err(PackError::BadWallpaperPath(path.to_string())),
    }
}

/// Decodes the whole image under size limits; returns `png` or `jpg`.
fn validate_image(bytes: &[u8]) -> Result<&'static str, PackError> {
    let bad = |e: &dyn std::fmt::Display| PackError::BadImage(e.to_string());
    let mut reader = image::ImageReader::new(Cursor::new(bytes))
        .with_guessed_format()
        .map_err(|e| bad(&e))?;
    let ext = match reader.format() {
        Some(image::ImageFormat::Png) => "png",
        Some(image::ImageFormat::Jpeg) => "jpg",
        _ => return Err(PackError::BadImage("only PNG and JPEG are accepted".into())),
    };
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(MAX_IMAGE_SIDE);
    limits.max_image_height = Some(MAX_IMAGE_SIDE);
    limits.max_alloc = Some(MAX_DECODE_ALLOC);
    reader.limits(limits);
    reader.decode().map_err(|e| bad(&e))?;
    Ok(ext)
}

// ---------------------------------------------------------------------------------------------
// Reading a pack

/// Reads at most `limit` bytes that really come out of the decompressor.
fn read_limited(mut r: impl Read, limit: u64, name: &str) -> Result<Vec<u8>, PackError> {
    let mut buf = Vec::new();
    (&mut r)
        .take(limit + 1)
        .read_to_end(&mut buf)
        .map_err(|e| PackError::NotAPack(format!("cannot unpack {name}: {e}")))?;
    if buf.len() as u64 > limit {
        return Err(PackError::EntryTooLarge {
            name: name.to_string(),
        });
    }
    Ok(buf)
}

/// An entry name made safe to show: no control characters, cut short.
fn display_name(name: &str) -> String {
    name.chars()
        .map(|c| if c.is_control() { '?' } else { c })
        .take(60)
        .collect()
}

fn read_pack(path: &Path) -> Result<Parsed, PackError> {
    if fs::metadata(path)?.len() > MAX_FILE_BYTES {
        return Err(PackError::FileTooLarge);
    }
    let mut archive = ZipArchive::new(BufReader::new(File::open(path)?))
        .map_err(|e| PackError::NotAPack(e.to_string()))?;
    if archive.len() > MAX_ENTRIES {
        return Err(PackError::TooManyEntries);
    }

    // Index the whitelisted entries. Nothing is extracted by name: the names only select what
    // to read into memory.
    let mut warnings = Vec::new();
    let mut theme_ix = None;
    let mut image_ix: Vec<(&'static str, usize)> = Vec::new();
    for i in 0..archive.len() {
        let entry = archive
            .by_index_raw(i)
            .map_err(|e| PackError::NotAPack(e.to_string()))?;
        let name = entry
            .name()
            .map_or_else(|_| "<unreadable name>".to_string(), |n| n.into_owned());
        let is_link = entry.is_symlink();
        let image = IMAGE_ENTRIES.iter().copied().find(|n| *n == name);
        if entry.is_dir() || is_link || (name != THEME_ENTRY && image.is_none()) {
            warnings.push(PackWarning::SkippedEntry(display_name(&name)));
        } else if name == THEME_ENTRY {
            if theme_ix.replace(i).is_some() {
                warnings.push(PackWarning::DuplicateEntry(name));
            }
        } else if let Some(image) = image {
            if image_ix.iter().any(|(n, _)| *n == image) {
                warnings.push(PackWarning::DuplicateEntry(name));
            } else {
                image_ix.push((image, i));
            }
        }
    }

    let theme_ix = theme_ix.ok_or(PackError::MissingTheme)?;
    let text = {
        let entry = archive
            .by_index(theme_ix)
            .map_err(|e| PackError::NotAPack(e.to_string()))?;
        read_limited(entry, MAX_THEME_TOML_BYTES, THEME_ENTRY)?
    };
    let text = String::from_utf8(text)
        .map_err(|_| PackError::BadTheme("theme.toml is not UTF-8 text".into()))?;
    let (meta, mut preset) = check_file(parse_theme(&text)?)?;

    let mut image = None;
    let mut used = None;
    if let WallpaperSpec::File { path } = &preset.look.wallpaper {
        let name = pack_image_name(path)?.to_string();
        let ix = image_ix
            .iter()
            .find(|(n, _)| *n == name)
            .map(|(_, ix)| *ix)
            .ok_or_else(|| PackError::MissingImage(name.clone()))?;
        let bytes = {
            let entry = archive
                .by_index(ix)
                .map_err(|e| PackError::NotAPack(e.to_string()))?;
            read_limited(entry, MAX_IMAGE_BYTES, &name)?
        };
        let ext = validate_image(&bytes)?;
        preset.look.wallpaper = WallpaperSpec::File {
            path: format!("{PACK_PREFIX}wallpaper.{ext}"),
        };
        used = Some(name);
        image = Some(Image { ext, bytes });
    }
    for (name, _) in &image_ix {
        if used.as_deref() != Some(*name) {
            warnings.push(PackWarning::UnusedImage((*name).to_string()));
        }
    }
    Ok(Parsed {
        meta,
        preset,
        image,
        warnings,
    })
}

/// Reads and fully checks a pack without installing anything.
pub fn inspect_pack(path: &Path) -> Result<PackSummary, PackError> {
    let p = read_pack(path)?;
    Ok(PackSummary {
        name: p.preset.name,
        meta: p.meta,
    })
}

// ---------------------------------------------------------------------------------------------
// Installed themes

fn stored_toml(meta: &PackMeta, preset: &Preset) -> Result<String, PackError> {
    let err = |e: &dyn std::fmt::Display| PackError::Write(e.to_string());
    let mut table =
        toml::Table::try_from(PackFile::new(meta, preset.clone())).map_err(|e| err(&e))?;
    for (_, v) in table.iter_mut() {
        shorten_floats(v);
    }
    toml::to_string_pretty(&table).map_err(|e| err(&e))
}

/// Every number in a preset is an `f32`, which TOML would print as its long `f64` expansion
/// (`0.30000001192092896`). The shortest form that reads back as the same `f32` is what a
/// person editing the file expects.
fn shorten_floats(v: &mut toml::Value) {
    match v {
        toml::Value::Float(f) => {
            if let Ok(short) = format!("{}", *f as f32).parse::<f64>() {
                *f = short;
            }
        }
        toml::Value::Array(a) => a.iter_mut().for_each(shorten_floats),
        toml::Value::Table(t) => t.iter_mut().for_each(|(_, v)| shorten_floats(v)),
        _ => {}
    }
}

fn image_file_name(ext: &str) -> String {
    format!("wallpaper.{ext}")
}

/// Ids of the folders under `themes_dir` (temp folders start with a dot and are skipped).
fn installed_ids(store: &Store) -> Vec<String> {
    let Ok(rd) = fs::read_dir(store.themes_dir()) else {
        return Vec::new();
    };
    let mut ids: Vec<String> = rd
        .flatten()
        .filter(|e| e.path().is_dir())
        .filter_map(|e| e.file_name().into_string().ok())
        .filter(|n| !n.starts_with('.'))
        .collect();
    ids.sort();
    ids
}

/// True when `dir` holds exactly this `theme.toml` text and image.
fn same_content(dir: &Path, toml_text: &str, image: Option<&Image>) -> bool {
    let Ok(existing) = fs::read_to_string(dir.join(THEME_ENTRY)) else {
        return false;
    };
    if existing != toml_text {
        return false;
    }
    match image {
        Some(img) => fs::read(dir.join(image_file_name(img.ext))).is_ok_and(|b| b == img.bytes),
        None => true,
    }
}

/// Imports the pack at `path` into `store`. On success the theme is on disk under
/// `store.themes_dir()` and shows up in [`list_imported`].
pub fn import_pack(store: &Store, path: &Path) -> Result<ImportedTheme, PackError> {
    let mut parsed = read_pack(path)?;
    let wanted = parsed.preset.id.clone();
    let imported = installed_ids(store);
    let builtin: Vec<String> = presets::builtin().into_iter().map(|p| p.id).collect();

    // The first free id. Importing the very same theme again lands on its own id and replaces
    // it; a different theme with the same id, a built-in, or a device name gets a suffix.
    let mut chosen = None;
    for n in 1..1000 {
        let id = with_suffix(&wanted, n);
        if is_reserved(&id) || builtin.contains(&id) {
            continue;
        }
        if imported.contains(&id) {
            parsed.preset.id = id.clone();
            let text = stored_toml(&parsed.meta, &parsed.preset)?;
            if same_content(&store.themes_dir().join(&id), &text, parsed.image.as_ref()) {
                chosen = Some(id);
                break;
            }
            continue;
        }
        chosen = Some(id);
        break;
    }
    let id = chosen.ok_or(PackError::NoFreeId)?;
    parsed.preset.id = id.clone();
    if id != wanted {
        parsed.warnings.push(PackWarning::IdChanged {
            from: wanted,
            to: id.clone(),
        });
    }
    let text = stored_toml(&parsed.meta, &parsed.preset)?;

    // Write beside the target and rename, so a crash never leaves a half-written theme.
    let themes = store.themes_dir();
    fs::create_dir_all(&themes)?;
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    let tmp = themes.join(format!(".tmp-{id}-{}-{nanos}", std::process::id()));
    let install = || -> Result<(), PackError> {
        fs::create_dir(&tmp)?;
        fs::write(tmp.join(THEME_ENTRY), &text)?;
        if let Some(img) = &parsed.image {
            fs::write(tmp.join(image_file_name(img.ext)), &img.bytes)?;
        }
        let target = themes.join(&id);
        if target.exists() {
            fs::remove_dir_all(&target)?;
        }
        fs::rename(&tmp, &target)?;
        Ok(())
    };
    if let Err(e) = install() {
        let _ = fs::remove_dir_all(&tmp);
        return Err(e);
    }
    Ok(ImportedTheme {
        id,
        name: parsed.preset.name,
        meta: parsed.meta,
        warnings: parsed.warnings,
    })
}

/// Loads one installed theme folder; `pack:` wallpaper paths become absolute.
fn load_installed(dir: &Path, id: &str) -> Result<Preset, PackError> {
    let bytes = read_limited(
        File::open(dir.join(THEME_ENTRY))?,
        MAX_THEME_TOML_BYTES,
        THEME_ENTRY,
    )?;
    let text = String::from_utf8(bytes)
        .map_err(|_| PackError::BadTheme("theme.toml is not UTF-8 text".into()))?;
    let (_, mut preset) = check_file(parse_theme(&text)?)?;
    // The folder name is the id, whatever the file says.
    preset.id = id.to_string();
    if let WallpaperSpec::File { path } = &preset.look.wallpaper {
        let name = pack_image_name(path)?;
        let file = dir.join(name);
        if !file.is_file() {
            return Err(PackError::MissingImage(name.to_string()));
        }
        preset.look.wallpaper = WallpaperSpec::File {
            path: file.to_string_lossy().into_owned(),
        };
    }
    Ok(preset)
}

/// The imported themes, sorted by id. A theme that no longer loads is skipped and logged.
pub fn list_imported(store: &Store) -> Vec<Preset> {
    let themes = store.themes_dir();
    installed_ids(store)
        .into_iter()
        .filter_map(|id| match load_installed(&themes.join(&id), &id) {
            Ok(p) => Some(p),
            Err(e) => {
                log::warn!("skipping imported theme {id}: {e}");
                None
            }
        })
        .collect()
}

/// Deletes an imported theme and the user's saved changes to it.
pub fn delete_imported(store: &Store, id: &str) -> Result<(), PackError> {
    if normalize_id(id) != id || !installed_ids(store).iter().any(|i| i == id) {
        return Err(PackError::NotImported(id.to_string()));
    }
    fs::remove_dir_all(store.themes_dir().join(id))?;
    let mut settings = store.load_settings()?;
    let had = settings.presets.remove(id).is_some();
    let was_selected = settings.selected.as_deref() == Some(id);
    if was_selected {
        settings.selected = None;
    }
    if had || was_selected {
        store.save_settings(&settings)?;
    }
    Ok(())
}

// ---------------------------------------------------------------------------------------------
// Writing a pack

/// Writes `preset` (with the user's changes already applied) to a `.veneer` file at `out_path`.
/// A wallpaper that is the user's own image goes into the pack as `wallpaper.<ext>`; if it
/// cannot (too big, unreadable, not PNG/JPEG) the pack gets a plain colour instead and the
/// warning says so.
pub fn export_pack(
    preset: &Preset,
    meta: &PackMeta,
    out_path: &Path,
) -> Result<Vec<PackWarning>, PackError> {
    let mut warnings = Vec::new();
    let mut p = preset.clone();
    p.id = normalize_id(&p.id);
    p.name = lossy(&p.name, MAX_NAME);
    p.tagline = lossy(&p.tagline, MAX_TAGLINE);
    p.tweaks = p.tweaks.clamped();
    p.shell.bar = p.shell.bar.clamped();
    p.look.wallpaper = p.look.wallpaper.clamped();
    let meta = PackMeta {
        format: FORMAT,
        author: lossy(&meta.author, MAX_AUTHOR),
        version: lossy(&meta.version, MAX_VERSION),
        description: meta
            .description
            .chars()
            .filter(|c| !c.is_control() || *c == '\n')
            .take(MAX_DESCRIPTION)
            .collect::<String>()
            .trim()
            .to_string(),
        license: lossy(&meta.license, MAX_LICENSE),
    };

    let mut image = None;
    if let WallpaperSpec::File { path } = &p.look.wallpaper {
        match export_image(path) {
            Ok(img) => {
                p.look.wallpaper = WallpaperSpec::File {
                    path: format!("{PACK_PREFIX}wallpaper.{}", img.ext),
                };
                image = Some(img);
            }
            Err(why) => {
                warnings.push(PackWarning::WallpaperDropped(why));
                p.look.wallpaper = WallpaperSpec::Solid {
                    color: p.look.accent,
                    grain: 0.0,
                };
            }
        }
    }

    let text = stored_toml(&meta, &p)?;
    let mut tmp = out_path.as_os_str().to_owned();
    tmp.push(".tmp");
    let tmp = PathBuf::from(tmp);
    let written = write_zip(&tmp, &text, image.as_ref());
    if let Err(e) = written.and_then(|()| fs::rename(&tmp, out_path).map_err(Into::into)) {
        let _ = fs::remove_file(&tmp);
        return Err(e);
    }
    Ok(warnings)
}

/// "Save as new theme": `preset` (the user's changes already applied) becomes an installed
/// theme called `name`. It is built as a `.veneer` file with [`export_pack`] and installed with
/// [`import_pack`], so a custom image is copied in as `pack:wallpaper.*`, the same checks run as
/// for any imported theme, and a taken id gets a `-2` suffix. The warnings of both steps come
/// back in `ImportedTheme::warnings`.
pub fn save_as_theme(
    store: &Store,
    preset: &Preset,
    name: &str,
    author: &str,
) -> Result<ImportedTheme, PackError> {
    let name = lossy(name, MAX_NAME);
    if name.trim().is_empty() {
        return Err(PackError::BadTheme("the theme needs a name".into()));
    }
    let mut p = preset.clone();
    p.id = normalize_id(&name);
    p.name = name;
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    fs::create_dir_all(store.cache_dir())?;
    let tmp = store
        .cache_dir()
        .join(format!(".save-{}-{nanos}.veneer", std::process::id()));
    let result = export_pack(&p, &PackMeta::new(author), &tmp).and_then(|mut warnings| {
        let mut done = import_pack(store, &tmp)?;
        warnings.append(&mut done.warnings);
        done.warnings = warnings;
        Ok(done)
    });
    let _ = fs::remove_file(&tmp);
    result
}

/// Checks a picture the user chose as a wallpaper with the limits packs use (PNG or JPEG, at most
/// 32 MB and 8192 pixels a side, decodes cleanly). Returns `png` or `jpg`.
pub fn check_image_file(path: &Path) -> Result<&'static str, PackError> {
    if fs::metadata(path)?.len() > MAX_IMAGE_BYTES {
        return Err(PackError::EntryTooLarge {
            name: display_name(&path.file_name().unwrap_or_default().to_string_lossy()),
        });
    }
    validate_image(&fs::read(path)?)
}

/// The user's wallpaper file as a pack image, or the reason it cannot be one.
fn export_image(path: &str) -> Result<Image, String> {
    let len = fs::metadata(path)
        .map_err(|e| format!("cannot read {path}: {e}"))?
        .len();
    if len > MAX_IMAGE_BYTES {
        return Err("the image is larger than 32 MB".to_string());
    }
    let bytes = fs::read(path).map_err(|e| format!("cannot read {path}: {e}"))?;
    let ext = validate_image(&bytes).map_err(|e| e.to_string())?;
    Ok(Image { ext, bytes })
}

fn write_zip(path: &Path, theme: &str, image: Option<&Image>) -> Result<(), PackError> {
    let werr = |e: zip::result::ZipError| PackError::Write(e.to_string());
    let mut zip = ZipWriter::new(File::create(path)?);
    let deflate = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
    zip.start_file(THEME_ENTRY, deflate).map_err(werr)?;
    zip.write_all(theme.as_bytes())?;
    if let Some(img) = image {
        // PNG and JPEG are compressed already.
        let stored = SimpleFileOptions::default().compression_method(CompressionMethod::Stored);
        zip.start_file(image_file_name(img.ext), stored)
            .map_err(werr)?;
        zip.write_all(&img.bytes)?;
    }
    zip.finish().map_err(werr)?.sync_all()?;
    Ok(())
}
