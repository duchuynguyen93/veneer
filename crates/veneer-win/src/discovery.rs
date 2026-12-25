//! The pure half of `veneer-probe taskbar`: registry snapshots, how they differ and the names
//! of taskbar edges. No Windows calls, so its tests run everywhere.

use std::collections::BTreeMap;

/// Key path fragments that change all the time and say nothing about settings.
const NOISY: &[&str] = &[
    "UserAssist",
    "RecentDocs",
    "RunMRU",
    "ComDlg32",
    "FeatureUsage",
    "TypedPaths",
    "WordWheelQuery",
    "SessionInfo",
    "BamThrottling",
    r"Search\RecentApps",
    "MountPoints2",
    "CapabilityAccessManager",
    "JumplistData",
];

/// `(key path, value name)` -> `(registry type number, raw data)`.
pub type Snapshot = BTreeMap<(String, String), (u32, Vec<u8>)>;

pub fn is_noisy(path: &str) -> bool {
    let path = path.to_ascii_lowercase();
    NOISY.iter().any(|n| path.contains(&n.to_ascii_lowercase()))
}

/// `APPBARDATA::uEdge` (`ABE_LEFT` ... `ABE_BOTTOM`) as a word.
pub fn edge_name(edge: u32) -> String {
    match edge {
        0 => "left".to_string(),
        1 => "top".to_string(),
        2 => "right".to_string(),
        3 => "bottom".to_string(),
        other => format!("unknown ({other})"),
    }
}

/// `0A 84 ...`.
pub fn hex(bytes: &[u8]) -> String {
    bytes
        .iter()
        .map(|b| format!("{b:02X}"))
        .collect::<Vec<_>>()
        .join(" ")
}

/// A value for the report: DWORDs and strings readable, everything else in hex.
pub fn render(ty: u32, data: &[u8]) -> String {
    let name = match ty {
        0 => "REG_NONE".to_string(),
        1 => "REG_SZ".to_string(),
        2 => "REG_EXPAND_SZ".to_string(),
        3 => "REG_BINARY".to_string(),
        4 => "REG_DWORD".to_string(),
        7 => "REG_MULTI_SZ".to_string(),
        11 => "REG_QWORD".to_string(),
        n => format!("type {n}"),
    };
    match ty {
        1 | 2 => {
            let wide: Vec<u16> = data
                .as_chunks::<2>()
                .0
                .iter()
                .map(|&c| u16::from_le_bytes(c))
                .collect();
            let text = String::from_utf16_lossy(&wide);
            format!("{name} {:?}", text.trim_end_matches('\0'))
        }
        4 => match <[u8; 4]>::try_from(data) {
            Ok(b) => {
                let n = u32::from_le_bytes(b);
                format!("{name} 0x{n:08X} ({n})")
            }
            Err(_) => format!("{name} (bad length) {}", hex(data)),
        },
        _ => format!("{name} ({} bytes) {}", data.len(), hex(data)),
    }
}

/// One entry per value that was added, removed or changed (type or data).
pub fn diff(before: &Snapshot, after: &Snapshot) -> Vec<String> {
    let full = |(path, name): &(String, String)| {
        let name = if name.is_empty() { "(Default)" } else { name };
        format!("{path}  value {name}")
    };
    let mut lines = Vec::new();
    for (k, new) in after {
        let shown = render(new.0, &new.1);
        match before.get(k) {
            Some(old) if old == new => {}
            Some(old) => lines.push(format!(
                "CHANGED  {}\n    was: {}\n    now: {shown}",
                full(k),
                render(old.0, &old.1)
            )),
            None => lines.push(format!("ADDED    {}\n    now: {shown}", full(k))),
        }
    }
    for (k, old) in before {
        if !after.contains_key(k) {
            lines.push(format!(
                "REMOVED  {}\n    was: {}",
                full(k),
                render(old.0, &old.1)
            ));
        }
    }
    lines
}

#[cfg(test)]
mod tests {
    use super::*;

    fn snapshot(entries: &[(&str, &str, u32, &[u8])]) -> Snapshot {
        entries
            .iter()
            .map(|(p, n, t, d)| ((p.to_string(), n.to_string()), (*t, d.to_vec())))
            .collect()
    }

    #[test]
    fn diff_reports_added_removed_and_changed_values() {
        let before = snapshot(&[
            (r"HKCU\A", "same", 4, &[1, 0, 0, 0]),
            (r"HKCU\A", "edge", 4, &[3, 0, 0, 0]),
            (r"HKCU\A", "gone", 3, &[0xAB, 0x0C]),
        ]);
        let after = snapshot(&[
            (r"HKCU\A", "same", 4, &[1, 0, 0, 0]),
            (r"HKCU\A", "edge", 4, &[1, 0, 0, 0]),
            (r"HKCU\B", "", 1, &[b'h', 0, b'i', 0, 0, 0]),
        ]);
        assert_eq!(
            diff(&before, &after),
            [
                "CHANGED  HKCU\\A  value edge\n    was: REG_DWORD 0x00000003 (3)\n    now: REG_DWORD 0x00000001 (1)",
                "ADDED    HKCU\\B  value (Default)\n    now: REG_SZ \"hi\"",
                "REMOVED  HKCU\\A  value gone\n    was: REG_BINARY (2 bytes) AB 0C",
            ]
        );
        assert!(diff(&after, &after).is_empty());
    }

    #[test]
    fn a_type_change_alone_is_a_change() {
        let before = snapshot(&[("k", "v", 3, &[1, 0, 0, 0])]);
        let after = snapshot(&[("k", "v", 4, &[1, 0, 0, 0])]);
        assert_eq!(diff(&before, &after).len(), 1);
    }

    #[test]
    fn values_render_as_hex_unless_readable() {
        assert_eq!(hex(&[0x00, 0x0A, 0xFF]), "00 0A FF");
        assert_eq!(render(3, &[0x30, 0x00]), "REG_BINARY (2 bytes) 30 00");
        assert_eq!(render(4, &[1]), "REG_DWORD (bad length) 01");
        assert_eq!(render(99, &[]), "type 99 (0 bytes) ");
    }

    #[test]
    fn noisy_paths_are_filtered_in_any_case() {
        assert!(is_noisy(
            r"Software\Microsoft\Windows\CurrentVersion\Explorer\UserAssist\{X}\Count"
        ));
        assert!(is_noisy(r"Software\x\Explorer\comdlg32"));
        assert!(is_noisy(r"Software\x\Search\RecentApps"));
        assert!(!is_noisy(
            r"Software\Microsoft\Windows\CurrentVersion\Explorer\StuckRects3"
        ));
        assert!(!is_noisy(r"Software\x\Search"));
        assert!(is_noisy(
            r"Software\Microsoft\Windows\CurrentVersion\CapabilityAccessManager\ConsentStore"
        ));
        assert!(!is_noisy(
            r"Software\Microsoft\Windows\CurrentVersion\CloudStore\Store"
        ));
    }

    #[test]
    fn edges_have_names() {
        let names: Vec<String> = (0..5).map(edge_name).collect();
        assert_eq!(names, ["left", "top", "right", "bottom", "unknown (4)"]);
    }
}
