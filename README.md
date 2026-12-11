# Veneer

One-click theming for Windows 11. Pick a preset, press **Apply**, and Veneer changes as much of the
system look as it can: light/dark mode, accent colour and palette, transparency, wallpaper, taskbar
alignment and auto-hide, Search / Task view / Widgets buttons, animations. Every preset has
fine-tuning sliders (corner radius, shadow, blur, opacity, glow) and switches.

Two ways back:

- **Restore original** returns the machine to exactly how it was before Veneer first touched it
  (a snapshot is taken on the first Apply and never overwritten).
- **Reset to Windows default** applies the factory Windows 11 look (light, accent #0078D4, default
  taskbar, stock wallpaper), after a confirmation step. It also takes the snapshot first if none
  exists, so Restore still works afterwards.

## Languages

The UI is available in English and Vietnamese (EN / VI switch in the title bar; the first run follows the
system language).

## Presets

Orchard, Overclock, Liquid Glass, Zen, Retro 95, Neon Tokyo, Paper, Nordic. Wallpapers are generated
in code at your screen resolution; no third-party artwork is shipped.

## Status

Milestone M1: the Windows backend (registry, taskbar auto-hide, animation flags, per-monitor wallpaper
through `IDesktopWallpaper`), a "Keep mine" switch per category, a CLI and `veneer-probe`. Windows 11
only. On macOS and Linux the app runs against an in-memory mock so the UI can be developed. Windows
builds are checked by CI (`windows-latest`, and a Windows 11 ARM job); a few details still need
confirming on a real PC, which is what `veneer-probe` is for. See `docs/plans/` for the roadmap.

## Command line

The same `veneer` executable; any argument means no window.

```text
veneer apply <preset-id> [--force]   apply a preset (uses your saved tweaks and Keep-mine choices)
veneer restore                       back to how the PC was before Veneer
veneer reset                         the Windows default look
veneer status                        build, snapshot, marker, selected preset
veneer --help
```

Output is one `[ok]`, `[skip]` or `[fail]` line per item. Exit code 0 done, 1 some item failed,
2 could not run (unknown preset, original look lost without `--force`, Windows too old).

## veneer-probe

`veneer-probe.exe` (from the CI artifact) reads what Windows says about the settings Veneer touches.
It only reads, except that checking which settings Windows protects writes each value back as it
is (and briefly writes and deletes a Windows-default value for ones that are absent), and `live`, which
flips a setting, asks what you saw and puts it back.

```text
veneer-probe        report: versions, registry values, taskbar, wallpaper, monitors
veneer-probe diff   change something in Windows Settings, see which registry values moved
veneer-probe live   try a few taskbar settings and answer y/n
```

Each run saves `veneer-probe-<date>-<time>.txt` next to where you ran it; send that file along.

## Logs and diagnostics

`%LOCALAPPDATA%\veneer\veneer.log` (emptied at start-up once it passes 1 MB). The bug button in the title
bar copies app version, backend facts, settings, the last report and the end of the log to the clipboard.

## Install

Download `veneer-<version>-windows-x64-setup.exe` from the
[Releases](https://github.com/duchuynguyen93/veneer/releases) page (or from the `veneer-release`
artifact of a run on the Actions tab; there is also a portable zip). It installs per user, no admin
rights needed. The build is not code-signed, so Windows SmartScreen shows "Windows protected your PC":
click **More info**, then **Run anyway**.

Uninstall from Settings, Apps. Uninstalling leaves `%APPDATA%\veneer` (settings and the snapshot of
your original theme) and `%LOCALAPPDATA%\veneer` (log, generated wallpapers) in place on purpose, so
**Restore original** still works if you reinstall. Delete those folders by hand to remove everything.

## Build

Rust 1.99.1 (pinned in `rust-toolchain.toml`).

```sh
cargo test --workspace
cargo run -p veneer-app
```

Set `VENEER_DATA_DIR` to keep settings, snapshots and generated wallpapers in a scratch folder while
developing; `VENEER_MOCK=1` forces the mock backend even on Windows.

The system tests in `crates/veneer-win/tests` change the theme and put it back, so they do nothing
unless `VENEER_SYSTEM_TESTS=1` is set. A plain `cargo test` on your PC leaves your theme alone.
CI sets it.

## License

MIT
