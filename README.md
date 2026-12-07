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

Milestone M0: the core library, the GPUI window and a mock backend. Nothing touches a real system
yet; the Windows backend arrives in M1. Windows 11 only; Windows builds are verified by CI only so
far. See `docs/plans/` for the roadmap.

## Build

Rust 1.99.1 (pinned in `rust-toolchain.toml`).

```sh
cargo test --workspace
cargo run -p veneer-app
```

Set `VENEER_DATA_DIR` to keep settings and snapshots in a scratch folder while developing.

## License

MIT
