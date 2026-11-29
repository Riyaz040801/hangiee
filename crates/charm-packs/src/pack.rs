//! `.charm` pack manifest v1 parser, validator, and folder/zip loader + safe installer.

use charm_render::{ChainStyle, ClaspStyle};
use image::RgbaImage;
use serde::{Deserialize, Deserializer, Serialize};
use std::io::Read;
use std::path::{Component, Path, PathBuf};
use zip::ZipArchive;

const MAX_ZIP_ENTRIES: usize = 32;
const MAX_SINGLE_FILE_BYTES: u64 = 16 * 1024 * 1024;
const MAX_TOTAL_UNPACKED_BYTES: u64 = 32 * 1024 * 1024;
const MAX_IMAGE_DIM: u32 = 4096;

/// Errors returned while loading, validating, or installing a `.charm` pack.
#[derive(Debug)]
pub enum PackError {
    Io(String),
    ManifestJson(String),
    Validation(String),
    ImageDecode(String),
    Archive(String),
}

impl std::fmt::Display for PackError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Io(e) => write!(f, "I/O error: {e}"),
            Self::ManifestJson(e) => write!(f, "invalid manifest.json: {e}"),
            Self::Validation(e) => write!(f, "pack validation failed: {e}"),
            Self::ImageDecode(e) => write!(f, "invalid image in pack: {e}"),
            Self::Archive(e) => write!(f, "invalid .charm archive: {e}"),
        }
    }
}

impl std::error::Error for PackError {}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ManifestAnchorPoint {
    pub x: f32,
    pub y: f32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ManifestVisuals {
    #[serde(default = "default_shadow")]
    pub drop_shadow: DropShadowValue,
    #[serde(default = "default_sheen")]
    pub sheen: f32,
}

impl Default for ManifestVisuals {
    fn default() -> Self {
        Self {
            drop_shadow: DropShadowValue(0.45),
            sheen: 0.25,
        }
    }
}

/// Accepts either a boolean (`true`/`false`) or numeric opacity (`0.0..=1.0`) in `manifest.json`.
#[derive(Debug, Clone, Copy, Serialize)]
#[serde(transparent)]
pub struct DropShadowValue(pub f32);

impl<'de> Deserialize<'de> for DropShadowValue {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        #[serde(untagged)]
        enum BoolOrFloat {
            Bool(bool),
            Float(f32),
        }
        match BoolOrFloat::deserialize(deserializer)? {
            BoolOrFloat::Bool(b) => Ok(Self(if b { 0.45 } else { 0.0 })),
            BoolOrFloat::Float(v) => Ok(Self(if v.is_finite() {
                v.clamp(0.0, 1.0)
            } else {
                0.45
            })),
        }
    }
}

fn default_shadow() -> DropShadowValue {
    DropShadowValue(0.45)
}

fn default_sheen() -> f32 {
    0.25
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ManifestPhysics {
    #[serde(default = "default_mass")]
    pub mass: f32,
    #[serde(default = "default_damping")]
    pub damping: f32,
    #[serde(default = "default_breeze")]
    pub breeze_sensitivity: f32,
    #[serde(default = "default_max_swing")]
    pub max_swing_deg: f32,
}

impl Default for ManifestPhysics {
    fn default() -> Self {
        Self {
            mass: 1.1,
            damping: 0.988,
            breeze_sensitivity: 0.6,
            max_swing_deg: 65.0,
        }
    }
}

fn default_mass() -> f32 {
    1.1
}
fn default_damping() -> f32 {
    0.988
}
fn default_breeze() -> f32 {
    0.6
}
fn default_max_swing() -> f32 {
    65.0
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ManifestChain {
    #[serde(default = "default_chain_style")]
    pub style: String,
    #[serde(default)]
    pub custom_segment_image: Option<String>,
    #[serde(default = "default_links")]
    pub links: usize,
    #[serde(default = "default_length_scale")]
    pub length_scale: f32,
    #[serde(default = "default_thickness")]
    pub thickness: f32,
    #[serde(default = "default_color")]
    pub color: String,
    #[serde(default = "default_clasp")]
    pub clasp: String,
    #[serde(default)]
    pub custom_clasp_image: Option<String>,
    #[serde(default)]
    pub clasp_anchor_point: Option<ManifestAnchorPoint>,
}

impl Default for ManifestChain {
    fn default() -> Self {
        Self {
            style: default_chain_style(),
            custom_segment_image: None,
            links: default_links(),
            length_scale: default_length_scale(),
            thickness: default_thickness(),
            color: default_color(),
            clasp: default_clasp(),
            custom_clasp_image: None,
            clasp_anchor_point: None,
        }
    }
}

fn default_chain_style() -> String {
    "metal-links".to_string()
}
fn default_links() -> usize {
    8
}
fn default_length_scale() -> f32 {
    1.0
}
fn default_thickness() -> f32 {
    1.0
}
fn default_color() -> String {
    "#FFD166".to_string()
}
fn default_clasp() -> String {
    "none".to_string()
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ManifestSound {
    #[serde(default)]
    pub clink_sfx: Option<String>,
    #[serde(default)]
    pub enabled_by_default: bool,
}

/// Schema v1 `.charm` pack `manifest.json`.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CharmManifest {
    pub schema_version: u32,
    pub id: String,
    pub name: String,
    pub author: String,
    pub version: String,
    pub charm_image: String,
    pub anchor_point: ManifestAnchorPoint,
    #[serde(default = "default_scale")]
    pub scale: f32,
    #[serde(default)]
    pub visuals: ManifestVisuals,
    #[serde(default)]
    pub physics: ManifestPhysics,
    #[serde(default)]
    pub default_chain: ManifestChain,
    #[serde(default)]
    pub sound: ManifestSound,
}

fn default_scale() -> f32 {
    1.0
}

/// Fully validated, decoded `.charm` pack ready to apply to a charm instance.
#[derive(Debug, Clone)]
pub struct LoadedCharmPack {
    pub manifest: CharmManifest,
    pub charm_image: RgbaImage,
    pub custom_segment_image: Option<RgbaImage>,
    pub custom_clasp_image: Option<RgbaImage>,
    pub chain_style: ChainStyle,
    pub clasp_style: ClaspStyle,
    pub chain_color: [f32; 4],
    pub source_dir: Option<PathBuf>,
    pub charm_image_path: Option<PathBuf>,
    pub custom_segment_path: Option<PathBuf>,
    pub custom_clasp_path: Option<PathBuf>,
}

/// Lightweight metadata summary for browsing installed & starter packs.
#[derive(Debug, Clone)]
pub struct InstalledPackSummary {
    pub id: String,
    pub name: String,
    pub author: String,
    pub version: String,
    pub path: PathBuf,
}

impl CharmManifest {
    /// Validates all schema fields, numeric ranges, and relative asset paths.
    pub fn validate(&self) -> Result<(), PackError> {
        if self.schema_version != 1 {
            return Err(PackError::Validation(format!(
                "unsupported schemaVersion {} (expected 1)",
                self.schema_version
            )));
        }
        if !is_valid_pack_id(&self.id) {
            return Err(PackError::Validation(format!(
                "invalid pack id '{}' (use 1-64 lowercase a-z, 0-9, '-' or '_')",
                self.id
            )));
        }
        if self.name.trim().is_empty() || self.name.len() > 80 {
            return Err(PackError::Validation(
                "pack name must be 1..=80 characters".to_string(),
            ));
        }
        if self.author.trim().is_empty() || self.author.len() > 80 {
            return Err(PackError::Validation(
                "pack author must be 1..=80 characters".to_string(),
            ));
        }
        if self.version.trim().is_empty() {
            return Err(PackError::Validation(
                "pack version cannot be empty".to_string(),
            ));
        }
        validate_relative_asset_path(&self.charm_image)?;
        if !self.anchor_point.x.is_finite()
            || !self.anchor_point.y.is_finite()
            || !(0.0..=1.0).contains(&self.anchor_point.x)
            || !(0.0..=1.0).contains(&self.anchor_point.y)
        {
            return Err(PackError::Validation(
                "anchorPoint coordinates must be within [0.0, 1.0]".to_string(),
            ));
        }
        if !self.scale.is_finite() || !(0.25..=3.0).contains(&self.scale) {
            return Err(PackError::Validation(
                "scale must be within [0.25, 3.0]".to_string(),
            ));
        }
        if !self.visuals.sheen.is_finite() || !(0.0..=1.0).contains(&self.visuals.sheen) {
            return Err(PackError::Validation(
                "visuals.sheen must be within [0.0, 1.0]".to_string(),
            ));
        }
        if !self.physics.mass.is_finite() || !(0.1..=10.0).contains(&self.physics.mass) {
            return Err(PackError::Validation(
                "physics.mass must be within [0.1, 10.0]".to_string(),
            ));
        }
        if !self.physics.damping.is_finite() || !(0.85..=0.999).contains(&self.physics.damping) {
            return Err(PackError::Validation(
                "physics.damping must be within [0.85, 0.999]".to_string(),
            ));
        }
        if !self.physics.breeze_sensitivity.is_finite()
            || !(0.0..=2.0).contains(&self.physics.breeze_sensitivity)
        {
            return Err(PackError::Validation(
                "physics.breezeSensitivity must be within [0.0, 2.0]".to_string(),
            ));
        }
        if !self.physics.max_swing_deg.is_finite()
            || !(5.0..=89.0).contains(&self.physics.max_swing_deg)
        {
            return Err(PackError::Validation(
                "physics.maxSwingDeg must be within [5.0, 89.0]".to_string(),
            ));
        }
        if !(2..=24).contains(&self.default_chain.links) {
            return Err(PackError::Validation(
                "defaultChain.links must be within 2..=24".to_string(),
            ));
        }
        if !self.default_chain.length_scale.is_finite()
            || !(0.5..=2.0).contains(&self.default_chain.length_scale)
        {
            return Err(PackError::Validation(
                "defaultChain.lengthScale must be within [0.5, 2.0]".to_string(),
            ));
        }
        if !self.default_chain.thickness.is_finite()
            || !(0.4..=2.5).contains(&self.default_chain.thickness)
        {
            return Err(PackError::Validation(
                "defaultChain.thickness must be within [0.4, 2.5]".to_string(),
            ));
        }
        parse_chain_style(&self.default_chain.style)?;
        parse_clasp_style(&self.default_chain.clasp)?;
        parse_hex_color(&self.default_chain.color)?;

        if let Some(seg) = &self.default_chain.custom_segment_image {
            validate_relative_asset_path(seg)?;
        }
        if let Some(clasp_img) = &self.default_chain.custom_clasp_image {
            validate_relative_asset_path(clasp_img)?;
        }
        if let Some(sfx) = &self.sound.clink_sfx {
            validate_relative_asset_path(sfx)?;
        }
        Ok(())
    }
}

/// Validates a pack ID (`[a-z0-9_-]{1,64}`).
pub fn is_valid_pack_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 64
        && id
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-' || b == b'_')
}

/// Ensures an asset path inside `manifest.json` is strictly relative and free of traversal (`..`).
pub fn validate_relative_asset_path(rel: &str) -> Result<PathBuf, PackError> {
    if rel.trim().is_empty() || rel.contains('\\') || rel.starts_with('/') {
        return Err(PackError::Validation(format!(
            "asset path '{rel}' must be a relative forward-slash path"
        )));
    }
    let path = Path::new(rel);
    let mut clean = PathBuf::new();
    for comp in path.components() {
        match comp {
            Component::Normal(seg) => {
                let s = seg.to_str().ok_or_else(|| {
                    PackError::Validation(format!("non-UTF-8 segment in asset path '{rel}'"))
                })?;
                if is_windows_reserved_name(s) {
                    return Err(PackError::Validation(format!(
                        "reserved filename '{s}' is not permitted in '{rel}'"
                    )));
                }
                clean.push(seg);
            }
            Component::CurDir => {}
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => {
                return Err(PackError::Validation(format!(
                    "unsafe path traversal in asset path '{rel}'"
                )));
            }
        }
    }
    if clean.as_os_str().is_empty() {
        return Err(PackError::Validation(format!("empty asset path '{rel}'")));
    }
    Ok(clean)
}

fn is_windows_reserved_name(segment: &str) -> bool {
    let stem = segment
        .split('.')
        .next()
        .unwrap_or(segment)
        .trim_end_matches([' ', '.'])
        .to_ascii_uppercase();
    matches!(
        stem.as_str(),
        "CON"
            | "PRN"
            | "AUX"
            | "NUL"
            | "COM1"
            | "COM2"
            | "COM3"
            | "COM4"
            | "COM5"
            | "COM6"
            | "COM7"
            | "COM8"
            | "COM9"
            | "LPT1"
            | "LPT2"
            | "LPT3"
            | "LPT4"
            | "LPT5"
            | "LPT6"
            | "LPT7"
            | "LPT8"
            | "LPT9"
    )
}

/// Parses a `manifest.json` chain style identifier into `ChainStyle`.
pub fn parse_chain_style(raw: &str) -> Result<ChainStyle, PackError> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "metal-links" | "metal_curb_links" | "metal" | "ball-bead" | "ball_bead"
        | "pearl-beads" | "pearl-kandi" | "kandi-beads" | "pearl" | "braided-cord" | "cord"
        | "ribbon" | "neon-wire" | "neon" => Ok(ChainStyle::MetalCurbLinks),
        "spider-web" | "spider_web" | "spiderweb" => Ok(ChainStyle::SpiderWeb),
        "venom-web" | "venom_web" | "venomweb" => Ok(ChainStyle::VenomWeb),
        "chain-web" | "chain_web" | "chainweb" => Ok(ChainStyle::ChainWeb),
        "flower-string" | "flower_string" | "flower" => Ok(ChainStyle::FlowerString),
        "custom" | "custom-segment" => Ok(ChainStyle::CustomSegment),
        other => Err(PackError::Validation(format!(
            "unknown chain style '{other}'"
        ))),
    }
}

/// Parses a `manifest.json` clasp style identifier into `ClaspStyle`.
pub fn parse_clasp_style(raw: &str) -> Result<ClaspStyle, PackError> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "" | "none" | "direct" | "lobster" | "split-ring" | "split_ring" | "magnetic"
        | "ribbon-bow" | "ribbon_bow" | "bow" => Ok(ClaspStyle::None),
        "custom" | "custom-image" | "custom_image" | "png" => Ok(ClaspStyle::CustomImage),
        other => Err(PackError::Validation(format!(
            "unknown clasp style '{other}'"
        ))),
    }
}

/// Parses `#RRGGBB` or `#RRGGBBAA` hex color strings into normalized sRGB `[f32; 4]`.
pub fn parse_hex_color(raw: &str) -> Result<[f32; 4], PackError> {
    let hex = raw
        .trim()
        .strip_prefix('#')
        .ok_or_else(|| PackError::Validation(format!("color '{raw}' must start with '#'")))?;
    if !hex.is_ascii() || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(PackError::Validation(format!("invalid hex color '{raw}'")));
    }
    let parse_byte = |i: usize| -> Result<f32, PackError> {
        u8::from_str_radix(&hex[i..i + 2], 16)
            .map(|v| v as f32 / 255.0)
            .map_err(|_| PackError::Validation(format!("invalid hex color '{raw}'")))
    };
    match hex.len() {
        6 => Ok([parse_byte(0)?, parse_byte(2)?, parse_byte(4)?, 1.0]),
        8 => Ok([
            parse_byte(0)?,
            parse_byte(2)?,
            parse_byte(4)?,
            parse_byte(6)?,
        ]),
        _ => Err(PackError::Validation(format!(
            "color '{raw}' must be #RRGGBB or #RRGGBBAA"
        ))),
    }
}

/// Loads a `.charm` pack from either an unpacked directory or a `.charm` / `.zip` file.
pub fn load_pack(path: &Path) -> Result<LoadedCharmPack, PackError> {
    if path.is_dir() {
        load_pack_from_dir(path)
    } else {
        load_pack_from_zip(path)
    }
}

/// Loads and validates a `.charm` pack from an unpacked folder containing `manifest.json`.
pub fn load_pack_from_dir(dir: &Path) -> Result<LoadedCharmPack, PackError> {
    let canon_dir = clean_pack_path(
        dir.canonicalize()
            .map_err(|e| PackError::Io(format!("failed to resolve {}: {e}", dir.display())))?,
    );
    let canon_manifest = clean_pack_path(
        canon_dir
            .join("manifest.json")
            .canonicalize()
            .map_err(|e| {
                PackError::Io(format!("missing manifest.json in {}: {e}", dir.display()))
            })?,
    );
    if !canon_manifest.starts_with(&canon_dir) {
        return Err(PackError::Validation(
            "manifest.json resolves outside pack directory".to_string(),
        ));
    }
    let raw = std::fs::read_to_string(&canon_manifest)
        .map_err(|e| PackError::Io(format!("failed to read {}: {e}", canon_manifest.display())))?;
    let manifest: CharmManifest =
        serde_json::from_str(&raw).map_err(|e| PackError::ManifestJson(e.to_string()))?;
    manifest.validate()?;

    let charm_rel = validate_relative_asset_path(&manifest.charm_image)?;
    let canon_charm =
        clean_pack_path(canon_dir.join(&charm_rel).canonicalize().map_err(|e| {
            PackError::Io(format!("missing charmImage {}: {e}", charm_rel.display()))
        })?);
    if !canon_charm.starts_with(&canon_dir) {
        return Err(PackError::Validation(
            "charmImage resolves outside pack directory".to_string(),
        ));
    }
    let charm_bytes = read_dir_file_capped(&canon_charm, MAX_SINGLE_FILE_BYTES)?;
    let charm_image = decode_rgba_png_bytes(&charm_bytes)?;

    let (custom_segment_image, custom_segment_path) = if let Some(seg_rel_str) =
        &manifest.default_chain.custom_segment_image
    {
        let seg_rel = validate_relative_asset_path(seg_rel_str)?;
        let canon_seg = clean_pack_path(canon_dir.join(&seg_rel).canonicalize().map_err(|e| {
            PackError::Io(format!(
                "missing customSegmentImage {}: {e}",
                seg_rel.display()
            ))
        })?);
        if !canon_seg.starts_with(&canon_dir) {
            return Err(PackError::Validation(
                "customSegmentImage resolves outside pack directory".to_string(),
            ));
        }
        let bytes = read_dir_file_capped(&canon_seg, MAX_SINGLE_FILE_BYTES)?;
        (Some(decode_rgba_png_bytes(&bytes)?), Some(canon_seg))
    } else {
        (None, None)
    };

    let (custom_clasp_image, custom_clasp_path) =
        if let Some(clasp_rel_str) = &manifest.default_chain.custom_clasp_image {
            let clasp_rel = validate_relative_asset_path(clasp_rel_str)?;
            let canon_clasp =
                clean_pack_path(canon_dir.join(&clasp_rel).canonicalize().map_err(|e| {
                    PackError::Io(format!(
                        "missing customClaspImage {}: {e}",
                        clasp_rel.display()
                    ))
                })?);
            if !canon_clasp.starts_with(&canon_dir) {
                return Err(PackError::Validation(
                    "customClaspImage resolves outside pack directory".to_string(),
                ));
            }
            let bytes = read_dir_file_capped(&canon_clasp, MAX_SINGLE_FILE_BYTES)?;
            (Some(decode_rgba_png_bytes(&bytes)?), Some(canon_clasp))
        } else {
            (None, None)
        };

    if let Some(sfx_rel_str) = &manifest.sound.clink_sfx {
        let sfx_rel = validate_relative_asset_path(sfx_rel_str)?;
        let canon_sfx =
            clean_pack_path(canon_dir.join(&sfx_rel).canonicalize().map_err(|e| {
                PackError::Io(format!("missing clinkSfx {}: {e}", sfx_rel.display()))
            })?);
        if !canon_sfx.starts_with(&canon_dir) {
            return Err(PackError::Validation(
                "clinkSfx resolves outside pack directory".to_string(),
            ));
        }
        let meta = std::fs::metadata(&canon_sfx).map_err(|e| PackError::Io(e.to_string()))?;
        if meta.len() > MAX_SINGLE_FILE_BYTES {
            return Err(PackError::Validation(
                "clinkSfx exceeds 16 MiB limit".to_string(),
            ));
        }
    }

    let chain_style = parse_chain_style(&manifest.default_chain.style)?;
    let clasp_style = parse_clasp_style(&manifest.default_chain.clasp)?;
    let chain_color = parse_hex_color(&manifest.default_chain.color)?;

    Ok(LoadedCharmPack {
        manifest,
        charm_image,
        custom_segment_image,
        custom_clasp_image,
        chain_style,
        clasp_style,
        chain_color,
        source_dir: Some(canon_dir),
        charm_image_path: Some(canon_charm),
        custom_segment_path,
        custom_clasp_path,
    })
}

/// Loads and validates a `.charm` pack directly from a `.charm` / `.zip` archive with zip-slip
/// and zip-bomb size limits.
pub fn load_pack_from_zip(zip_path: &Path) -> Result<LoadedCharmPack, PackError> {
    let file = std::fs::File::open(zip_path)
        .map_err(|e| PackError::Io(format!("failed to open {}: {e}", zip_path.display())))?;
    let mut archive = ZipArchive::new(file).map_err(|e| PackError::Archive(e.to_string()))?;
    if archive.len() > MAX_ZIP_ENTRIES {
        return Err(PackError::Archive(format!(
            "archive has {} entries (max {MAX_ZIP_ENTRIES})",
            archive.len()
        )));
    }

    let mut total_bytes = 0u64;
    let manifest_bytes = read_zip_entry_capped(&mut archive, "manifest.json", 512 * 1024)?;
    total_bytes += manifest_bytes.len() as u64;
    let manifest: CharmManifest = serde_json::from_slice(&manifest_bytes)
        .map_err(|e| PackError::ManifestJson(e.to_string()))?;
    manifest.validate()?;

    let charm_rel = validate_relative_asset_path(&manifest.charm_image)?;
    let charm_key = charm_rel.to_string_lossy().replace('\\', "/");
    let charm_bytes = read_zip_entry_capped(
        &mut archive,
        &charm_key,
        MAX_SINGLE_FILE_BYTES.min(MAX_TOTAL_UNPACKED_BYTES.saturating_sub(total_bytes)),
    )?;
    total_bytes += charm_bytes.len() as u64;
    let charm_image = decode_rgba_png_bytes(&charm_bytes)?;

    let custom_segment_image = if let Some(seg_rel_str) =
        &manifest.default_chain.custom_segment_image
    {
        let seg_rel = validate_relative_asset_path(seg_rel_str)?;
        let seg_key = seg_rel.to_string_lossy().replace('\\', "/");
        let remaining = MAX_TOTAL_UNPACKED_BYTES.saturating_sub(total_bytes);
        let bytes =
            read_zip_entry_capped(&mut archive, &seg_key, MAX_SINGLE_FILE_BYTES.min(remaining))?;
        total_bytes += bytes.len() as u64;
        Some(decode_rgba_png_bytes(&bytes)?)
    } else {
        None
    };

    let custom_clasp_image = if let Some(clasp_rel_str) = &manifest.default_chain.custom_clasp_image
    {
        let clasp_rel = validate_relative_asset_path(clasp_rel_str)?;
        let clasp_key = clasp_rel.to_string_lossy().replace('\\', "/");
        let remaining = MAX_TOTAL_UNPACKED_BYTES.saturating_sub(total_bytes);
        let bytes = read_zip_entry_capped(
            &mut archive,
            &clasp_key,
            MAX_SINGLE_FILE_BYTES.min(remaining),
        )?;
        total_bytes += bytes.len() as u64;
        Some(decode_rgba_png_bytes(&bytes)?)
    } else {
        None
    };

    if let Some(sfx_rel_str) = &manifest.sound.clink_sfx {
        let sfx_rel = validate_relative_asset_path(sfx_rel_str)?;
        let sfx_key = sfx_rel.to_string_lossy().replace('\\', "/");
        let remaining = MAX_TOTAL_UNPACKED_BYTES.saturating_sub(total_bytes);
        let _sfx_bytes =
            read_zip_entry_capped(&mut archive, &sfx_key, MAX_SINGLE_FILE_BYTES.min(remaining))?;
    }

    let chain_style = parse_chain_style(&manifest.default_chain.style)?;
    let clasp_style = parse_clasp_style(&manifest.default_chain.clasp)?;
    let chain_color = parse_hex_color(&manifest.default_chain.color)?;

    Ok(LoadedCharmPack {
        manifest,
        charm_image,
        custom_segment_image,
        custom_clasp_image,
        chain_style,
        clasp_style,
        chain_color,
        source_dir: None,
        charm_image_path: None,
        custom_segment_path: None,
        custom_clasp_path: None,
    })
}

/// Validates a `.charm` folder or zip archive and atomically installs it into `packs_dir/<id>/`.
pub fn install_pack_into_dir(
    source: &Path,
    packs_dir: &Path,
) -> Result<LoadedCharmPack, PackError> {
    let loaded = load_pack(source)?;
    std::fs::create_dir_all(packs_dir)
        .map_err(|e| PackError::Io(format!("failed to create {}: {e}", packs_dir.display())))?;

    let dest_dir = packs_dir.join(&loaded.manifest.id);
    if source.is_dir()
        && let (Ok(canon_src), Ok(canon_dest)) = (source.canonicalize(), dest_dir.canonicalize())
        && canon_src == canon_dest
    {
        return load_pack_from_dir(&dest_dir);
    }

    let staging_dir = packs_dir.join(format!(
        ".staging-{}-{}",
        loaded.manifest.id,
        std::process::id()
    ));
    if staging_dir.exists() {
        let _ = std::fs::remove_dir_all(&staging_dir);
    }
    std::fs::create_dir_all(&staging_dir)
        .map_err(|e| PackError::Io(format!("failed to create {}: {e}", staging_dir.display())))?;

    let stage_result = stage_pack_contents(source, &loaded, &staging_dir)
        .and_then(|()| load_pack_from_dir(&staging_dir));
    if let Err(err) = stage_result {
        let _ = std::fs::remove_dir_all(&staging_dir);
        return Err(err);
    }

    if dest_dir.exists() {
        std::fs::remove_dir_all(&dest_dir)
            .map_err(|e| PackError::Io(format!("failed to replace {}: {e}", dest_dir.display())))?;
    }
    std::fs::rename(&staging_dir, &dest_dir).map_err(|e| {
        let _ = std::fs::remove_dir_all(&staging_dir);
        PackError::Io(format!("failed to finalize {}: {e}", dest_dir.display()))
    })?;

    load_pack_from_dir(&dest_dir)
}

fn stage_pack_contents(
    source: &Path,
    loaded: &LoadedCharmPack,
    staging_dir: &Path,
) -> Result<(), PackError> {
    if source.is_dir() {
        let manifest_json = serde_json::to_string_pretty(&loaded.manifest)
            .map_err(|e| PackError::ManifestJson(e.to_string()))?;
        std::fs::write(staging_dir.join("manifest.json"), manifest_json)
            .map_err(|e| PackError::Io(e.to_string()))?;

        let charm_rel = validate_relative_asset_path(&loaded.manifest.charm_image)?;
        if let Some(parent) = staging_dir.join(&charm_rel).parent() {
            std::fs::create_dir_all(parent).map_err(|e| PackError::Io(e.to_string()))?;
        }
        if let Some(src_charm) = &loaded.charm_image_path {
            std::fs::copy(src_charm, staging_dir.join(&charm_rel))
                .map_err(|e| PackError::Io(e.to_string()))?;
        }
        if let (Some(seg_rel_str), Some(src_seg)) = (
            &loaded.manifest.default_chain.custom_segment_image,
            &loaded.custom_segment_path,
        ) {
            let seg_rel = validate_relative_asset_path(seg_rel_str)?;
            if let Some(parent) = staging_dir.join(&seg_rel).parent() {
                std::fs::create_dir_all(parent).map_err(|e| PackError::Io(e.to_string()))?;
            }
            std::fs::copy(src_seg, staging_dir.join(&seg_rel))
                .map_err(|e| PackError::Io(e.to_string()))?;
        }
        if let (Some(clasp_rel_str), Some(src_clasp)) = (
            &loaded.manifest.default_chain.custom_clasp_image,
            &loaded.custom_clasp_path,
        ) {
            let clasp_rel = validate_relative_asset_path(clasp_rel_str)?;
            if let Some(parent) = staging_dir.join(&clasp_rel).parent() {
                std::fs::create_dir_all(parent).map_err(|e| PackError::Io(e.to_string()))?;
            }
            std::fs::copy(src_clasp, staging_dir.join(&clasp_rel))
                .map_err(|e| PackError::Io(e.to_string()))?;
        }
        if let (Some(sfx_rel_str), Some(src_dir)) =
            (&loaded.manifest.sound.clink_sfx, &loaded.source_dir)
        {
            let sfx_rel = validate_relative_asset_path(sfx_rel_str)?;
            let src_sfx = src_dir.join(&sfx_rel);
            if let Some(parent) = staging_dir.join(&sfx_rel).parent() {
                std::fs::create_dir_all(parent).map_err(|e| PackError::Io(e.to_string()))?;
            }
            std::fs::copy(&src_sfx, staging_dir.join(&sfx_rel))
                .map_err(|e| PackError::Io(e.to_string()))?;
        }
    } else {
        let file = std::fs::File::open(source).map_err(|e| PackError::Io(e.to_string()))?;
        let mut archive = ZipArchive::new(file).map_err(|e| PackError::Archive(e.to_string()))?;
        if archive.len() > MAX_ZIP_ENTRIES {
            return Err(PackError::Archive(format!(
                "archive has {} entries (max {MAX_ZIP_ENTRIES})",
                archive.len()
            )));
        }
        let mut total_bytes = 0u64;
        for i in 0..archive.len() {
            let mut entry = archive
                .by_index(i)
                .map_err(|e| PackError::Archive(e.to_string()))?;
            if entry.is_dir() {
                continue;
            }
            if entry.is_symlink() {
                return Err(PackError::Validation(
                    "symlinks are not permitted inside .charm archives".to_string(),
                ));
            }
            let entry_name = entry
                .name()
                .map_err(|e| PackError::Archive(e.to_string()))?;
            let rel = validate_relative_asset_path(entry_name.as_ref())?;
            let out_path = staging_dir.join(&rel);
            if let Some(parent) = out_path.parent() {
                std::fs::create_dir_all(parent).map_err(|e| PackError::Io(e.to_string()))?;
            }
            let mut buf = Vec::new();
            entry
                .by_ref()
                .take(MAX_SINGLE_FILE_BYTES + 1)
                .read_to_end(&mut buf)
                .map_err(|e| PackError::Archive(e.to_string()))?;
            if buf.len() as u64 > MAX_SINGLE_FILE_BYTES {
                return Err(PackError::Archive(
                    "zip entry exceeds 16 MiB limit".to_string(),
                ));
            }
            total_bytes += buf.len() as u64;
            if total_bytes > MAX_TOTAL_UNPACKED_BYTES {
                return Err(PackError::Archive(
                    "zip total exceeds 32 MiB limit".to_string(),
                ));
            }
            std::fs::write(&out_path, &buf).map_err(|e| PackError::Io(e.to_string()))?;
        }
    }
    Ok(())
}

fn clean_pack_path(path: PathBuf) -> PathBuf {
    #[cfg(windows)]
    {
        if let Some(s) = path.to_str()
            && let Some(stripped) = s.strip_prefix(r"\\?\")
            && !stripped.starts_with("UNC\\")
        {
            return PathBuf::from(stripped);
        }
    }
    path
}

fn read_dir_file_capped(path: &Path, max_bytes: u64) -> Result<Vec<u8>, PackError> {
    let meta = std::fs::metadata(path).map_err(|e| PackError::Io(e.to_string()))?;
    if meta.len() > max_bytes {
        return Err(PackError::Validation(format!(
            "asset '{}' exceeds max allowed size ({max_bytes} bytes)",
            path.display()
        )));
    }
    std::fs::read(path).map_err(|e| PackError::Io(e.to_string()))
}

/// Returns the user's installed packs directory (`<data_dir>/Hangiee/packs`).
pub fn user_packs_dir() -> Option<PathBuf> {
    directories::ProjectDirs::from("com", "hangiee", "Hangiee")
        .map(|dirs| dirs.data_dir().join("packs"))
}

fn slugify_pack_id(raw: &str) -> String {
    let mut slug: String = raw
        .trim()
        .to_ascii_lowercase()
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '-'
            }
        })
        .collect();
    while slug.contains("--") {
        slug = slug.replace("--", "-");
    }
    let trimmed = slug.trim_matches('-').to_string();
    if trimmed.is_empty() {
        "custom-charm".to_string()
    } else {
        trimmed.chars().take(48).collect()
    }
}

fn chain_style_manifest_id(style: ChainStyle) -> &'static str {
    match style {
        ChainStyle::MetalCurbLinks => "metal-links",
        ChainStyle::SpiderWeb => "spider-web",
        ChainStyle::VenomWeb => "venom-web",
        ChainStyle::ChainWeb => "chain-web",
        ChainStyle::FlowerString => "flower-string",
        ChainStyle::CustomSegment => "custom",
    }
}

fn clasp_style_manifest_id(style: ClaspStyle) -> &'static str {
    match style {
        ClaspStyle::None => "none",
        ClaspStyle::CustomImage => "custom",
    }
}

/// Saves the given charm appearance & physics preset as a reusable `.charm` library bundle
/// inside `packs_dir/<slug>/` so imported PNGs become part of the user's library.
pub fn save_charm_to_library_dir(
    packs_dir: &Path,
    name: &str,
    appearance: &charm_render::CharmAppearance,
    physics_cfg: &charm_physics::PhysicsConfig,
    sfx_enabled: bool,
) -> Result<LoadedCharmPack, PackError> {
    std::fs::create_dir_all(packs_dir)
        .map_err(|e| PackError::Io(format!("failed to create {}: {e}", packs_dir.display())))?;

    let display_name = if name.trim().is_empty() {
        "Custom Charm".to_string()
    } else {
        name.trim().chars().take(64).collect()
    };
    let id = slugify_pack_id(&display_name);
    let dest_dir = packs_dir.join(&id);
    std::fs::create_dir_all(&dest_dir)
        .map_err(|e| PackError::Io(format!("failed to create {}: {e}", dest_dir.display())))?;

    appearance
        .charm_image
        .save_with_format(dest_dir.join("charm.png"), image::ImageFormat::Png)
        .map_err(|e| PackError::Io(format!("failed to save charm.png: {e}")))?;

    let custom_segment_image = if let Some(seg) = &appearance.custom_segment_image {
        seg.save_with_format(dest_dir.join("link.png"), image::ImageFormat::Png)
            .map_err(|e| PackError::Io(format!("failed to save link.png: {e}")))?;
        Some("link.png".to_string())
    } else {
        None
    };

    let custom_clasp_image = if let Some(clasp) = &appearance.custom_clasp_image {
        clasp
            .save_with_format(dest_dir.join("clasp.png"), image::ImageFormat::Png)
            .map_err(|e| PackError::Io(format!("failed to save clasp.png: {e}")))?;
        Some("clasp.png".to_string())
    } else {
        None
    };

    let hex_color = format!(
        "#{:02X}{:02X}{:02X}{:02X}",
        (appearance.chain_color[0].clamp(0.0, 1.0) * 255.0).round() as u8,
        (appearance.chain_color[1].clamp(0.0, 1.0) * 255.0).round() as u8,
        (appearance.chain_color[2].clamp(0.0, 1.0) * 255.0).round() as u8,
        (appearance.chain_color[3].clamp(0.0, 1.0) * 255.0).round() as u8,
    );

    let manifest = CharmManifest {
        schema_version: 1,
        id,
        name: display_name,
        author: "User".to_string(),
        version: "1.0.0".to_string(),
        charm_image: "charm.png".to_string(),
        anchor_point: ManifestAnchorPoint {
            x: appearance.anchor_point.x.clamp(0.0, 1.0),
            y: appearance.anchor_point.y.clamp(0.0, 1.0),
        },
        scale: appearance.scale.clamp(0.25, 3.0),
        visuals: ManifestVisuals {
            drop_shadow: DropShadowValue(appearance.drop_shadow.clamp(0.0, 1.0)),
            sheen: appearance.sheen.clamp(0.0, 1.0),
        },
        physics: ManifestPhysics {
            mass: physics_cfg.charm_mass.clamp(0.1, 10.0),
            damping: physics_cfg.damping.clamp(0.85, 0.999),
            breeze_sensitivity: physics_cfg.breeze_sensitivity.clamp(0.0, 2.0),
            max_swing_deg: physics_cfg.max_swing_deg.clamp(5.0, 89.0),
        },
        default_chain: ManifestChain {
            style: chain_style_manifest_id(appearance.chain_style).to_string(),
            custom_segment_image,
            links: appearance.chain_links.clamp(2, 24),
            length_scale: appearance.chain_length_scale.clamp(0.5, 2.0),
            thickness: appearance.chain_thickness.clamp(0.4, 2.5),
            color: hex_color,
            clasp: clasp_style_manifest_id(appearance.clasp_style).to_string(),
            custom_clasp_image,
            clasp_anchor_point: Some(ManifestAnchorPoint {
                x: appearance.clasp_anchor_point.x.clamp(0.0, 1.0),
                y: appearance.clasp_anchor_point.y.clamp(0.0, 1.0),
            }),
        },
        sound: ManifestSound {
            clink_sfx: None,
            enabled_by_default: sfx_enabled,
        },
    };
    manifest.validate()?;

    let json = serde_json::to_string_pretty(&manifest)
        .map_err(|e| PackError::ManifestJson(e.to_string()))?;
    std::fs::write(dest_dir.join("manifest.json"), json)
        .map_err(|e| PackError::Io(e.to_string()))?;

    load_pack_from_dir(&dest_dir)
}

/// Scans `dir` for valid unpacked `.charm` pack folders and `.charm` zip files.
pub fn discover_packs_in_dir(dir: &Path) -> Vec<InstalledPackSummary> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut found = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        let is_bundle = path.is_dir()
            || path
                .extension()
                .and_then(|e| e.to_str())
                .is_some_and(|ext| {
                    ext.eq_ignore_ascii_case("charm") || ext.eq_ignore_ascii_case("zip")
                });
        if !is_bundle {
            continue;
        }
        if let Ok(loaded) = load_pack(&path) {
            found.push(InstalledPackSummary {
                id: loaded.manifest.id,
                name: loaded.manifest.name,
                author: loaded.manifest.author,
                version: loaded.manifest.version,
                path,
            });
        }
    }
    found.sort_by(|a, b| a.name.cmp(&b.name));
    found
}

fn read_zip_entry_capped(
    archive: &mut ZipArchive<std::fs::File>,
    name: &str,
    max_bytes: u64,
) -> Result<Vec<u8>, PackError> {
    let entry = archive
        .by_name(name)
        .map_err(|e| PackError::Archive(format!("missing '{name}' in archive: {e}")))?;
    if entry.is_symlink() {
        return Err(PackError::Validation(format!(
            "entry '{name}' cannot be a symlink"
        )));
    }
    let mut buf = Vec::new();
    entry
        .take(max_bytes + 1)
        .read_to_end(&mut buf)
        .map_err(|e| PackError::Archive(format!("failed reading '{name}': {e}")))?;
    if buf.len() as u64 > max_bytes {
        return Err(PackError::Archive(format!(
            "entry '{name}' exceeds max allowed size ({max_bytes} bytes)"
        )));
    }
    Ok(buf)
}

fn decode_rgba_png_bytes(bytes: &[u8]) -> Result<RgbaImage, PackError> {
    let mut reader = image::ImageReader::new(std::io::Cursor::new(bytes))
        .with_guessed_format()
        .map_err(|e| PackError::ImageDecode(e.to_string()))?;
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(MAX_IMAGE_DIM);
    limits.max_image_height = Some(MAX_IMAGE_DIM);
    limits.max_alloc = Some(96 * 1024 * 1024);
    reader.limits(limits);

    let img = reader
        .decode()
        .map_err(|e| PackError::ImageDecode(e.to_string()))?
        .to_rgba8();
    let (w, h) = img.dimensions();
    if w == 0 || h == 0 || w > MAX_IMAGE_DIM || h > MAX_IMAGE_DIM {
        return Err(PackError::ImageDecode(format!(
            "invalid image dimensions {w}x{h} (must be 1..={MAX_IMAGE_DIM})"
        )));
    }
    Ok(img)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use zip::write::SimpleFileOptions;

    fn sample_manifest() -> CharmManifest {
        CharmManifest {
            schema_version: 1,
            id: "test-eye".to_string(),
            name: "Test Eye".to_string(),
            author: "Riyaz".to_string(),
            version: "1.0.0".to_string(),
            charm_image: "charm.png".to_string(),
            anchor_point: ManifestAnchorPoint { x: 0.5, y: 0.1 },
            scale: 1.0,
            visuals: ManifestVisuals::default(),
            physics: ManifestPhysics::default(),
            default_chain: ManifestChain::default(),
            sound: ManifestSound::default(),
        }
    }

    #[test]
    fn rejects_path_traversal_and_invalid_ids() {
        assert!(validate_relative_asset_path("../../etc/passwd").is_err());
        assert!(validate_relative_asset_path("/abs/path.png").is_err());
        assert!(validate_relative_asset_path("sub\\charm.png").is_err());
        assert!(validate_relative_asset_path("assets/charm.png").is_ok());

        let mut bad = sample_manifest();
        bad.id = "../bad".to_string();
        assert!(bad.validate().is_err());
    }

    #[test]
    fn loads_and_installs_zip_charm_bundle() {
        let tmp = std::env::temp_dir().join("hangiee_pack_zip_test");
        let _ = std::fs::remove_dir_all(&tmp);
        std::fs::create_dir_all(&tmp).unwrap();

        let zip_path = tmp.join("sample.charm");
        let mut png_bytes = Vec::new();
        RgbaImage::from_pixel(16, 16, image::Rgba([255, 200, 100, 255]))
            .write_to(
                &mut std::io::Cursor::new(&mut png_bytes),
                image::ImageFormat::Png,
            )
            .unwrap();

        let manifest_json = serde_json::to_vec_pretty(&sample_manifest()).unwrap();
        {
            let f = std::fs::File::create(&zip_path).unwrap();
            let mut zw = zip::ZipWriter::new(f);
            zw.start_file("manifest.json", SimpleFileOptions::default())
                .unwrap();
            zw.write_all(&manifest_json).unwrap();
            zw.start_file("charm.png", SimpleFileOptions::default())
                .unwrap();
            zw.write_all(&png_bytes).unwrap();
            zw.finish().unwrap();
        }

        let install_root = tmp.join("installed");
        let installed = install_pack_into_dir(&zip_path, &install_root).expect("install zip");
        assert_eq!(installed.manifest.id, "test-eye");
        assert_eq!(installed.charm_image.dimensions(), (16, 16));
        assert!(installed.charm_image_path.is_some());

        let found = discover_packs_in_dir(&install_root);
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].id, "test-eye");

        // Reinstalling the already-installed directory over itself must not delete it.
        let reinstalled =
            install_pack_into_dir(&found[0].path, &install_root).expect("reinstall in place");
        assert_eq!(reinstalled.manifest.id, "test-eye");

        // Failing zip containing traversal entry must not destroy existing installed pack.
        let bad_zip_path = tmp.join("bad.charm");
        {
            let f = std::fs::File::create(&bad_zip_path).unwrap();
            let mut zw = zip::ZipWriter::new(f);
            zw.start_file("manifest.json", SimpleFileOptions::default())
                .unwrap();
            zw.write_all(&manifest_json).unwrap();
            zw.start_file("charm.png", SimpleFileOptions::default())
                .unwrap();
            zw.write_all(&png_bytes).unwrap();
            zw.start_file("../escape.txt", SimpleFileOptions::default())
                .unwrap();
            zw.write_all(b"evil").unwrap();
            zw.finish().unwrap();
        }
        assert!(install_pack_into_dir(&bad_zip_path, &install_root).is_err());
        assert!(load_pack_from_dir(&found[0].path).is_ok());

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn rejects_utf8_hex_color_reserved_names_and_bad_breeze() {
        assert!(parse_hex_color("#ééé").is_err());
        assert!(parse_hex_color("#+12233").is_err());
        assert!(parse_hex_color("#FFAA00").is_ok());
        assert!(validate_relative_asset_path("CON.png").is_err());
        assert!(validate_relative_asset_path("sub/nul.png").is_err());

        let mut bad = sample_manifest();
        bad.physics.breeze_sensitivity = -1.0;
        assert!(bad.validate().is_err());
        bad.physics.breeze_sensitivity = f32::NAN;
        assert!(bad.validate().is_err());
    }

    #[test]
    fn loads_bundled_starter_packs() {
        let starter_root =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/starter-charms");
        let found = discover_packs_in_dir(&starter_root);
        assert!(
            found.iter().any(|p| p.id == "evil-eye"),
            "expected evil-eye starter pack in {}, got {} packs",
            starter_root.display(),
            found.len()
        );
        for pack in found {
            let loaded = load_pack_from_dir(&pack.path).expect("valid starter pack");
            assert!(!loaded.manifest.name.is_empty());
            assert!(loaded.charm_image_path.is_some());
        }
    }

    #[test]
    fn parses_new_chain_and_custom_clasp_styles_and_saves_library_pack() {
        assert_eq!(
            parse_chain_style("spider-web").unwrap(),
            ChainStyle::SpiderWeb
        );
        assert_eq!(
            parse_chain_style("venom-web").unwrap(),
            ChainStyle::VenomWeb
        );
        assert_eq!(
            parse_chain_style("chain-web").unwrap(),
            ChainStyle::ChainWeb
        );
        assert_eq!(
            parse_chain_style("flower-string").unwrap(),
            ChainStyle::FlowerString
        );
        assert_eq!(
            parse_clasp_style("custom").unwrap(),
            ClaspStyle::CustomImage
        );

        let tmp = std::env::temp_dir().join("hangiee_library_save_test");
        let _ = std::fs::remove_dir_all(&tmp);

        let appearance = charm_render::CharmAppearance {
            chain_style: ChainStyle::SpiderWeb,
            chain_links: 10,
            chain_length_scale: 1.35,
            clasp_style: ClaspStyle::CustomImage,
            custom_clasp_image: Some(std::sync::Arc::new(RgbaImage::from_pixel(
                12,
                16,
                image::Rgba([255, 255, 255, 255]),
            ))),
            clasp_anchor_point: glam::Vec2::new(0.5, 0.8),
            ..Default::default()
        };
        let phys = charm_physics::PhysicsConfig::default();
        let saved = save_charm_to_library_dir(&tmp, "My Spider Charm", &appearance, &phys, false)
            .expect("save charm pack to library");
        assert_eq!(saved.manifest.id, "my-spider-charm");
        assert_eq!(saved.chain_style, ChainStyle::SpiderWeb);
        assert_eq!(saved.clasp_style, ClaspStyle::CustomImage);
        assert!((saved.manifest.default_chain.length_scale - 1.35).abs() < 1e-4);
        assert!(saved.custom_clasp_image.is_some());

        let _ = std::fs::remove_dir_all(&tmp);
    }
}
