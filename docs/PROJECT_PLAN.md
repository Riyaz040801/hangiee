# Hangiee - Project Plan & Architecture

Lightweight, modular hanging charms and customizable chains for Windows, macOS, and Linux.

## 1. Core Goals

1. **Low footprint:** Runs quietly in the background (~15-25 MB idle RAM). When charms are still, rendering pauses at 0 FPS so CPU/GPU usage stays near zero.
2. **Doesn't block work or games:** Transparent pixels pass mouse clicks straight through, and fullscreen apps (games, movies, presentations) automatically hide and pause the overlay.
3. **Customizable charms & chains:**
   - Drop in any transparent PNG and click directly on the image to set the keyring/hook point.
   - Built-in chain styles (metal curb links, ball-bead, pearl/kandi beads, braided cord, ribbon, neon wire) plus support for custom repeating chain-link PNGs.
   - Controls for chain length, thickness, color tint, clasp style, charm scale, drop shadow, and subtle gloss sheen.
4. **Satisfying physics:**
   - Damped Verlet rope/chain + angular tilt on the charm.
   - Grab & fling with the mouse, optional cursor breeze when moving past quickly, and optional subtle clink SFX (muted by default).
5. **Flexible placement:**
   - Hang from the top edge of any monitor (draggable left-to-right) or toggle Pin Mode to place a charm anywhere on screen.
   - Run multiple charms at once and switch between saved layout profiles.
6. **Community-friendly & DMCA-safe:**
   - Portable `.charm` bundle format (`manifest.json` + PNGs).
   - The public repo ships only original, copyright-safe starter charms (Evil Eye, my personal logo, and original gaming-inspired charms). Users can drag-and-drop any personal or fan PNG locally in one click.

## 2. Tech Stack

- **Language:** Rust
- **Windowing & Rendering:** `winit` + `wgpu` (cross-platform, HiDPI, single renderer for both overlay and preview)
- **Customizer UI:** `egui` (only loaded while the Customizer window is open; unloads when closed)
- **System Tray:** `tray-icon`
- **Packaging:** GitHub Actions building Windows (`.msi`/`.exe` + `.zip`), macOS (`.dmg`), and Linux (`.AppImage`/`.tar.gz`), plus an in-app Launch on Startup option
- **License:** MIT

## 3. Workspace Structure

```text
hangiee/
├── crates/
│   ├── charm-physics/      # Verlet chain solver, rigid tilt, breeze, idle-sleep check
│   ├── charm-render/       # wgpu HiDPI PNG rendering, procedural & custom-link chains
│   ├── charm-packs/        # .charm folder/zip loader, manifest validation, profiles
│   ├── charm-platform/     # Transparent click-through overlay, fullscreen detect, autostart
│   ├── charm-studio/       # On-demand egui customizer (PNG import, hook picker, sliders)
│   └── charm-app/          # Entry point, system tray, multi-charm coordinator, optional SFX
├── assets/
│   ├── starter-charms/     # Evil Eye, creator logo, original gaming-inspired charms
│   └── chains/             # Default clasps, link textures, optional clink SFX
├── docs/
│   ├── PROJECT_PLAN.md     # Project plan and architecture notes
│   └── CHARM_PACK_GUIDE.md # Guide for creating and sharing .charm packs
└── .github/workflows/
    └── release.yml         # Automated Win/macOS/Linux release builds
```

### Design Notes
- **`charm-physics`**: Fixed-timestep Verlet integration with angular damping on the charm and an `is_settled()` check so the app enters Idle Sleep once motion stops.
- **`charm-render`**: Shares the exact same `wgpu` pipeline between the desktop overlay and the Studio live preview.
- **`charm-platform`**: Wraps OS-specific window transparency, per-pixel hit-testing, fullscreen detection, and startup registration behind a clean trait.
- **`charm-packs`**: Validates `manifest.json` safely and exposes a clean `Trigger` / `Module` boundary so optional future add-ons (like audio-beat bounce, APNG/GIF support, or charm stacking in v1.1+) take 0 MB unless enabled.

## 4. `.charm` Pack Format (v1 Draft)

Users can install a pack by dropping a folder or `.charm` zip into the packs directory or onto the Customizer window:

```json
{
  "schemaVersion": 1,
  "id": "evil-eye",
  "name": "Evil Eye",
  "author": "Riyaz",
  "version": "1.0.0",
  "charmImage": "charm.png",
  "anchorPoint": { "x": 0.5, "y": 0.08 },
  "scale": 1.0,
  "visuals": {
    "dropShadow": true,
    "sheen": 0.25
  },
  "physics": {
    "mass": 1.1,
    "damping": 0.985,
    "breezeSensitivity": 0.6,
    "maxSwingDeg": 65
  },
  "defaultChain": {
    "style": "metal-links",
    "customSegmentImage": null,
    "links": 8,
    "thickness": 1.0,
    "color": "#FFD166",
    "clasp": "lobster"
  },
  "sound": {
    "clinkSfx": null,
    "enabledByDefault": false
  }
}
```

## 5. Roadmap & Epics

### Epic 1 - Core Engine, Physics & Transparent Overlay (MVP)
- Cargo workspace setup (`charm-physics`, `charm-render`, `charm-platform`, `charm-app`)
- Cross-platform transparent, always-on-top, per-pixel click-through window
- Verlet chain + charm tilt physics, grab & fling, optional cursor breeze
- Idle Sleep (0 FPS when still) and system tray menu (Pause, Reload, Quit)

### Epic 2 - Chain & Charm Customization Studio
- On-demand `egui` Customizer window that unloads when closed
- Drag-and-drop PNG importer + click-to-set hook/keyring anchor editor
- Built-in procedural chains + custom repeating chain-link PNG support
- Real-time sliders for length, thickness, color tint, clasp, scale, shadow, and sheen

### Epic 3 - Multi-Charm, Profiles & Comfort Features
- Multiple simultaneous charms, multi-monitor top-edge placement, and Pin-Anywhere mode
- Saved layout profiles (`profiles.json`)
- Fullscreen auto-hide detection
- Optional subtle clink SFX (off by default) and Launch on Startup toggle

### Epic 4 - Portable `.charm` Packs & Starter Collection
- `.charm` folder/zip loader and validator
- Internal `Trigger` / `Module` hook boundary for optional v1.1+ features
- Starter pack: Evil Eye, my logo charm, original stylized gaming-inspired charms, and default chain textures
- `docs/CHARM_PACK_GUIDE.md` for creators

### Epic 5 - Cross-Platform Release Pipeline & Public Launch
- GitHub Actions workflow building Windows (`.msi`/`.exe` + `.zip`), macOS (`.dmg`), and Linux (`.AppImage`/`.tar.gz`)
- Demo GIFs/screenshots in `README.md`, `CONTRIBUTING.md`, and issue templates
- `v0.1.0` public GitHub Release with pre-built binaries and starter pack
