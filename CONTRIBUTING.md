# Contributing to Hangiee

Thank you for helping make Hangiee better! Whether you're fixing a physics edge case, improving cross-platform window handling, or sharing an original `.charm` pack, contributions are very welcome.

## Development Setup

### Prerequisites
- **Rust toolchain (2024 edition):** install via [rustup.rs](https://rustup.rs/) with `rustfmt` and `clippy`.
- **Windows:** MSVC build tools (no extra system libraries needed).
- **macOS:** Xcode Command Line Tools (`xcode-select --install`).
- **Linux (Ubuntu / Debian):**
  ```bash
  sudo apt-get update
  sudo apt-get install -y libasound2-dev libx11-dev libxkbcommon-dev libwayland-dev pkg-config
  ```

### Workspace Structure

| Crate | Responsibility |
| --- | --- |
| `charm-physics` | Fixed-timestep Verlet chain solver, cursor breeze, grab/fling, Idle Sleep |
| `charm-render` | `wgpu` overlay renderer, procedural chains/clasps, hit mask, PNG clamping |
| `charm-packs` | `.charm` pack `manifest.json` validator, atomic folder/zip installer, `profiles.json`, `CharmModule` hooks |
| `charm-platform` | OS transparent click-through hit-testing, fullscreen auto-hide, Launch-on-Startup |
| `charm-studio` | On-demand `egui` Customizer Studio window (unloads GPU state cleanly on close) |
| `charm-app` | Tray app, multi-monitor overlay coordinator, multi-charm collisions, SFX |

### Running & Verifying Changes

Run the same checks enforced in CI before opening a pull request:

```bash
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
cargo run --bin charm-app
```

If you regenerate the starter charms or chain textures, run:

```bash
cargo run -p charm-packs --example generate_starter_assets
```

## Contributing `.charm` Packs

See [docs/CHARM_PACK_GUIDE.md](docs/CHARM_PACK_GUIDE.md) for the schema v1 specification and security rules.

**Copyright / DMCA Policy:** Only submit original artwork or assets for which you hold explicit redistribution rights. Hangiee never accepts ripped game sprites or unlicensed copyrighted characters in starter collections.

## Pull Request Checklist
1. Keep changes focused and modular.
2. Add unit tests for new logic in `charm-physics`, `charm-packs`, `charm-render`, or `charm-platform`.
3. Confirm `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets -- -D warnings`, and `cargo test --workspace` pass cleanly.
4. Reference the related issue (e.g. `Closes #123`).
