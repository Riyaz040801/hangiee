# Hangiee

Lightweight, customizable hanging charms and chains for your desktop.  
Built in native Rust (`winit` + `wgpu` + `egui`) for Windows, macOS, and Linux.

[![CI](https://github.com/Riyaz040801/hangiee/actions/workflows/ci.yml/badge.svg)](https://github.com/Riyaz040801/hangiee/actions/workflows/ci.yml)
![Version](https://img.shields.io/badge/version-v0.1.0-blue)
![License](https://img.shields.io/badge/license-MIT-green)
![Rust](https://img.shields.io/badge/rust-2024%20edition-orange)

<p align="center">
  <img src="assets/media/hangiee-demo.gif" alt="Hangiee Verlet chain physics & multi-charm collision demo" width="520" />
</p>

## Highlights

- **Ultra-lightweight native runtime:** Built with Rust, `winit`, and `wgpu`. Sleeps cleanly at **0 FPS** when charms settle (`Idle Sleep`) and unloads Customizer Studio GPU resources completely when the window closes.
- **Desktop-first overlay:** True per-pixel click-through on transparent regions, HiDPI crisp rendering, multi-monitor support, and automatic hiding whenever a fullscreen game or video is active.
- **Interactive Verlet physics:** Drag charms and watch them swing & collide subtly, adjust top clasps (`Top Edge` or `Pin Anywhere`), react to cursor breeze, and enable optional synthesized clink/chime SFX per charm (muted by default).
- **Live Customizer Studio:** Drop in any transparent PNG or `.charm` pack, click to set the keyring hook point (with one-click Auto-Detect & JSON coordinate copy), customize chains (`Metal Curb Links`, `Ball Bead`, `Pearl / Kandi Beads`, `Braided Cord`, `Ribbon`, `Neon Wire`, or your own repeating link PNG) and clasps (`Lobster`, `Split Ring`, `Magnetic`, `Ribbon Bow`).
- **Multi-charm & saved layouts:** Hang multiple charms across monitors, switch named layout profiles (`profiles.json`), and toggle Launch on Startup cleanly without background bloat.
- **Portable `.charm` packs:** Shareable folder/zip format with schema v1 validation, zip-slip/zip-bomb protection, and an included copyright-safe starter collection.

## Starter Collection

All bundled charms and chains are original, DMCA-safe artwork stored in [`assets/starter-charms/`](assets/starter-charms) and [`assets/chains/`](assets/chains):

<p align="center">
  <img src="assets/media/starter-showcase.png" alt="Hangiee starter charms: Evil Eye, Riyaz Emblem, Ruby Pixel Heart, Arcane Mana Shard" width="760" />
</p>

| Pack ID | Name | Chain / Clasp |
| --- | --- | --- |
| `evil-eye` | Evil Eye | Gold `metal-links` + `lobster` (`#FFD166`) |
| `riyaz-logo` | Riyaz Emblem | Gold `ball-bead` + `split-ring` (`#F4C454`) |
| `pixel-heart` | Ruby Pixel Heart | Pink `ribbon` + `ribbon-bow` (`#FF6B8B`) |
| `mana-crystal` | Arcane Mana Shard | Custom `link.png` + `magnetic` (`#6BE2FF`) |

## Installation

### Pre-built Releases
Download the latest archive for your platform from [GitHub Releases](https://github.com/Riyaz040801/hangiee/releases):

- **Windows (`x86_64`):** `hangiee-v*-windows-x86_64.zip` *(recommended complete bundle with `hangiee.exe`, `assets/`, and `docs/`)`, or standalone `hangiee-v*-windows-x86_64.exe` *(uses built-in Evil Eye; pair with `starter-packs.zip` or drag `.charm`/`.png` files into Studio)*
- **macOS (Universal Apple Silicon + Intel):** `hangiee-v*-macos-universal.dmg` (`Hangiee.app`)
- **Linux (`x86_64`):** `hangiee-v*-linux-x86_64.AppImage` or `hangiee-v*-linux-x86_64.tar.gz`
- **Starter `.charm` Packs:** `hangiee-v*-starter-packs.zip`

### Building from Source

```bash
# Linux dependencies (Ubuntu/Debian):
# sudo apt-get install -y libasound2-dev libx11-dev libxkbcommon-dev libwayland-dev pkg-config

git clone https://github.com/Riyaz040801/hangiee.git
cd hangiee
cargo run --release --bin charm-app
```

## Controls & Usage

- **Left-drag charm:** Swing and fling the charm.
- **Left-drag top clasp:** Slide horizontally along the screen top edge (or move freely anywhere in `Pin Anywhere` mode).
- **Right-click charm (or Tray -> `Open Studio...`):** Open the **Customizer Studio** to switch starter/installed `.charm` packs, drop PNGs or `.charm` archives, manage multiple charms/monitors, or switch profiles.
- **System Tray:** Switch profiles quickly, toggle Pause/Hide, Reload Monitors, toggle Fullscreen Auto-Hide, or toggle Launch on Startup.

## Creating & Sharing `.charm` Packs

See [`docs/CHARM_PACK_GUIDE.md`](docs/CHARM_PACK_GUIDE.md) for the complete `manifest.json` schema v1 reference, Studio anchor coordinate workflow, security limits, and community guidelines.

## Workspace Layout

```text
hangiee/
├── crates/
│   ├── charm-physics/    # Fixed-timestep Verlet chain solver, tilt, breeze, Idle Sleep
│   ├── charm-render/     # wgpu HiDPI PNG & procedural/custom chain rendering
│   ├── charm-packs/      # .charm pack loader/validator, profiles store, CharmModule hooks
│   ├── charm-platform/   # OS transparent click-through overlay, fullscreen check, autostart
│   ├── charm-studio/     # On-demand egui customizer window (unloads on close)
│   └── charm-app/        # App entry point, system tray, multi-charm coordinator, SFX
├── assets/
│   ├── starter-charms/   # Original starter .charm packs
│   ├── chains/           # Default custom chain segment PNGs
│   └── media/            # Demo GIF & starter showcase media
└── docs/                 # Project plan & .charm pack creation guide
```

## Contributing

Contributions are welcome! Check [CONTRIBUTING.md](CONTRIBUTING.md) for local setup, CI verification commands, and pack submission rules.

## License

MIT — see [LICENSE](LICENSE).
