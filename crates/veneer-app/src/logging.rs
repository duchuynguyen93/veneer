//! Log file in the cache folder (appended, emptied at start-up once it passes 1 MB), plus
//! stderr in debug builds.

use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};

use veneer_core::Store;

const MAX_BYTES: u64 = 1_000_000;

struct Tee {
    file: Option<File>,
}

impl Write for Tee {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        if let Some(f) = &mut self.file {
            let _ = f.write_all(buf);
        }
        if cfg!(debug_assertions) {
            let _ = io::stderr().write_all(buf);
        }
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        if let Some(f) = &mut self.file {
            let _ = f.flush();
        }
        Ok(())
    }
}

pub fn init(store: &Store) {
    let path = store.log_path();
    let _ = fs::create_dir_all(store.cache_dir());
    if fs::metadata(&path).is_ok_and(|m| m.len() > MAX_BYTES) {
        let _ = File::create(&path);
    }
    let file = OpenOptions::new()
        .create(true)
        .append(true)
        .open(&path)
        .ok();
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("info"))
        .target(env_logger::Target::Pipe(Box::new(Tee { file })))
        .init();
}

/// The last `n` lines of the log, for diagnostics.
pub fn tail(store: &Store, n: usize) -> String {
    let text = fs::read_to_string(store.log_path()).unwrap_or_default();
    let lines: Vec<&str> = text.lines().collect();
    lines[lines.len().saturating_sub(n)..].join("\n")
}
