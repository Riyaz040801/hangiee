# Hangiee

Lightweight, customizable hanging charms and chains for your desktop.  
Built in native Rust (`winit` + `wgpu` + `egui`) for Windows, macOS, and Linux.

![Status](https://img.shields.io/badge/status-planning-blue)
![License](https://img.shields.io/badge/license-MIT-green)
![Rust](https://img.shields.io/badge/language-Rust-orange)

## About

I'm building Hangiee because most desktop widgets either eat too much RAM or get in the way when you're gaming or working. Hangiee lets you hang custom transparent PNG charms from the top edge of your screen (or pin them anywhere) with smooth chain physics and customizable chain styles.

### Planned Features
- **Very lightweight:** Pure native Rust + GPU rendering, targeting ~15-25 MB idle RAM and dropping to 0 FPS when the charm stops moving.
- **Stays out of your way:** Click-through on transparent pixels and auto-hides whenever a fullscreen game or video is active.
- **Fun physics:** Verlet chain simulation with grab & fling, optional cursor breeze, and optional subtle sound effects (off by default).
- **Custom PNGs + custom chains:** Drop in any PNG, click where the hook attaches, and customize the chain (metal links, beads, cord, ribbon, neon, or your own repeating link PNG).
- **Multiple charms & profiles:** Hang multiple charms across monitors and save layouts.
- **Modular `.charm` packs:** Shareable folder/zip format (`manifest.json` + PNGs) so anyone can make and share packs.

## Docs

- Full plan & architecture: [docs/PROJECT_PLAN.md](docs/PROJECT_PLAN.md)
- Roadmap & Epics: tracked in the project board and issues.

## Planned Project Layout

```text
hangiee/
├── crates/
│   ├── charm-physics/    # Verlet chain solver, tilt, breeze impulse, idle sleep
│   ├── charm-render/     # wgpu HiDPI PNG & procedural/custom chain rendering
│   ├── charm-packs/      # .charm pack loader, manifest validation, profiles
│   ├── charm-platform/   # OS transparent click-through overlay & fullscreen check
│   ├── charm-studio/     # On-demand egui customizer window (closes when done)
│   └── charm-app/        # App entry point, system tray, multi-charm manager
├── assets/               # Starter charms & default chain styles
└── docs/                 # Project docs & pack creation guide
```

## License

MIT — see [LICENSE](LICENSE).
