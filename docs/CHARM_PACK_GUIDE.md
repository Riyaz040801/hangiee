# Creating & Sharing `.charm` Packs

Hangiee uses a portable, self-contained `.charm` pack format so anyone can create, share, and install custom charms and chains in one click.

## 1. Pack Structure

A `.charm` pack can be distributed either as:
- **An unpacked folder** (e.g. `my-charm/`)
- **A `.charm` zip bundle** (a standard `.zip` archive renamed to `my-charm.charm`)

Inside the root of the folder or `.charm` zip:

```text
my-charm/
├── manifest.json       # Required metadata & default physics/chain config
├── charm.png           # Required transparent RGBA PNG (max 4096x4096)
└── link.png            # Optional repeating chain-link segment PNG
```

> **Security & Safety:** All asset paths inside `manifest.json` must be relative forward-slash paths inside the pack (no `..`, leading `/`, or symlinks). Archives are capped at 32 entries and 32 MiB unpacked.

---

## 2. `manifest.json` Reference (Schema v1)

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

### Field Reference

| Field | Type / Range | Notes |
| --- | --- | --- |
| `schemaVersion` | `1` | Must be `1`. |
| `id` | `^[a-z0-9_-]{1,64}$` | Unique lowercase slug (also used as the install folder name). |
| `name`, `author`, `version` | non-empty strings | Displayed in Hangiee Studio's pack browser. |
| `charmImage` | relative PNG path | Transparent RGBA PNG recommended (`192x192` to `512x512`). |
| `anchorPoint` | `{ x: 0..1, y: 0..1 }` | Normalized keyring/hook point (`(0, 0)` top-left, `(1, 1)` bottom-right). Click **Copy Coords** next to Studio's **Anchor Editor** to copy exact JSON. |
| `scale` | `0.25..=3.0` | Visual scale multiplier (`1.0` ≈ `96px` on the major axis). |
| `visuals.dropShadow` | `bool` or `0.0..=1.0` | Soft drop shadow toggle or opacity (`true` = `0.45`). |
| `visuals.sheen` | `0.0..=1.0` | Subtle diagonal gloss sheen intensity. |
| `physics.mass` | `0.1..=10.0` | Controls swing responsiveness (`1.1` default). |
| `physics.damping` | `0.85..=0.999` | Higher values swing longer before Idle Sleep. |
| `physics.breezeSensitivity` | `0.0..=2.0` | How strongly fast cursor movement nudges the charm (`0` disables). |
| `physics.maxSwingDeg` | `5..=89` | Maximum charm rotation angle in degrees. |
| `defaultChain.style` | string | One of: `"metal-links"`, `"ball-bead"`, `"pearl-beads"`, `"braided-cord"`, `"ribbon"`, `"neon-wire"`, `"custom"`. |
| `defaultChain.customSegmentImage` | relative PNG path or `null` | Upright repeating chain link PNG used when `style` is `"custom"`. |
| `defaultChain.links` | `2..=24` | Number of Verlet chain segments. |
| `defaultChain.thickness` | `0.4..=2.5` | Chain & clasp width multiplier. |
| `defaultChain.color` | `#RRGGBB` or `#RRGGBBAA` | Hex tint applied to procedural chains & clasps. |
| `defaultChain.clasp` | string | One of: `"lobster"`, `"split-ring"`, `"magnetic"`, `"ribbon-bow"`. |
| `sound.clinkSfx` | relative path or `null` | Optional custom SFX reference (path validated on install; reserved for future v1.1+ custom SFX playback). |
| `sound.enabledByDefault` | `bool` | Keep `false` so newly installed packs respect muted-by-default comfort. |

---

## 3. Installing & Testing a Pack

1. Open **Hangiee Studio** from the system tray (`Open Studio...`) or right-click a charm.
2. Either **drag and drop** your `.charm` file (or pack folder) onto the Studio window, or click **Install .charm Pack...**.
3. Hangiee validates `manifest.json` and images, installs the pack to your local Hangiee packs directory, and applies it live.

## 4. Copyright & Community Guidelines

Only publish original artwork or assets you have explicit permission to redistribute in public repositories and community packs. Hangiee ships exclusively with original, copyright-safe starter charms in `assets/starter-charms/`.
