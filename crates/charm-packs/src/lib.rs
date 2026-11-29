//! Layout profiles (`profiles.json`), `.charm` pack loading/validation, and v1.1+ Module hooks.

pub mod modules;
pub mod pack;

pub use modules::{CharmModule, ModuleCommand, ModuleRegistry, TriggerEvent};
pub use pack::{
    CharmManifest, InstalledPackSummary, LoadedCharmPack, PackError, discover_packs_in_dir,
    install_pack_into_dir, load_pack, load_pack_from_dir, load_pack_from_zip,
    save_charm_to_library_dir, user_packs_dir,
};

use charm_physics::AnchorMode;
use charm_render::{ChainStyle, CharmAppearance, ClaspStyle};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::path::{Path, PathBuf};

/// Persisted configuration for a single charm instance inside a layout profile.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct CharmProfileEntry {
    pub id: String,
    pub name: String,
    pub monitor_index: usize,
    pub anchor_mode: AnchorMode,
    pub anchor: [f32; 2],
    pub charm_image_path: Option<PathBuf>,
    pub anchor_point: [f32; 2],
    pub scale: f32,
    pub drop_shadow: f32,
    pub sheen: f32,
    pub chain_style: ChainStyle,
    pub chain_links: usize,
    pub chain_length_scale: f32,
    pub chain_thickness: f32,
    pub chain_color: [f32; 4],
    pub clasp_style: ClaspStyle,
    pub custom_segment_path: Option<PathBuf>,
    pub tint_custom_segment: bool,
    pub custom_clasp_path: Option<PathBuf>,
    pub tint_custom_clasp: bool,
    pub clasp_anchor_point: [f32; 2],
    pub sfx_enabled: bool,
    pub mass: f32,
    pub damping: f32,
    pub breeze_sensitivity: f32,
    pub max_swing_deg: f32,
}

impl Default for CharmProfileEntry {
    fn default() -> Self {
        let app = CharmAppearance::default();
        let phys = charm_physics::PhysicsConfig::default();
        Self {
            id: "charm-1".to_string(),
            name: "Evil Eye".to_string(),
            monitor_index: 0,
            anchor_mode: AnchorMode::TopEdge,
            anchor: [400.0, 0.0],
            charm_image_path: None,
            anchor_point: [app.anchor_point.x, app.anchor_point.y],
            scale: app.scale,
            drop_shadow: app.drop_shadow,
            sheen: app.sheen,
            chain_style: app.chain_style,
            chain_links: app.chain_links,
            chain_length_scale: app.chain_length_scale,
            chain_thickness: app.chain_thickness,
            chain_color: app.chain_color,
            clasp_style: app.clasp_style,
            custom_segment_path: None,
            tint_custom_segment: app.tint_custom_segment,
            custom_clasp_path: None,
            tint_custom_clasp: app.tint_custom_clasp,
            clasp_anchor_point: [app.clasp_anchor_point.x, app.clasp_anchor_point.y],
            sfx_enabled: false,
            mass: phys.charm_mass,
            damping: phys.damping,
            breeze_sensitivity: phys.breeze_sensitivity,
            max_swing_deg: phys.max_swing_deg,
        }
    }
}

impl CharmProfileEntry {
    /// Clamps and sanitizes all numeric fields and identifiers after deserialization.
    pub fn sanitize(&mut self, fallback_name: &str) {
        if self.name.trim().is_empty() {
            self.name = fallback_name.to_string();
        }
        if !self.anchor[0].is_finite() {
            self.anchor[0] = 400.0;
        }
        if !self.anchor[1].is_finite() {
            self.anchor[1] = 0.0;
        }
        self.anchor_point[0] = if self.anchor_point[0].is_finite() {
            self.anchor_point[0].clamp(0.0, 1.0)
        } else {
            0.5
        };
        self.anchor_point[1] = if self.anchor_point[1].is_finite() {
            self.anchor_point[1].clamp(0.0, 1.0)
        } else {
            0.14
        };
        self.scale = if self.scale.is_finite() {
            self.scale.clamp(0.25, 3.0)
        } else {
            1.0
        };
        self.drop_shadow = if self.drop_shadow.is_finite() {
            self.drop_shadow.clamp(0.0, 1.0)
        } else {
            0.45
        };
        self.sheen = if self.sheen.is_finite() {
            self.sheen.clamp(0.0, 1.0)
        } else {
            0.25
        };
        self.chain_links = self.chain_links.clamp(2, 24);
        self.chain_length_scale = if self.chain_length_scale.is_finite() {
            self.chain_length_scale.clamp(0.5, 2.0)
        } else {
            1.0
        };
        self.chain_thickness = if self.chain_thickness.is_finite() {
            self.chain_thickness.clamp(0.4, 2.5)
        } else {
            1.0
        };
        self.clasp_anchor_point[0] = if self.clasp_anchor_point[0].is_finite() {
            self.clasp_anchor_point[0].clamp(0.0, 1.0)
        } else {
            0.5
        };
        self.clasp_anchor_point[1] = if self.clasp_anchor_point[1].is_finite() {
            self.clasp_anchor_point[1].clamp(0.0, 1.0)
        } else {
            0.85
        };
        for c in &mut self.chain_color {
            *c = if c.is_finite() {
                c.clamp(0.0, 1.0)
            } else {
                1.0
            };
        }
        self.mass = if self.mass.is_finite() {
            self.mass.clamp(0.1, 10.0)
        } else {
            1.1
        };
        self.damping = if self.damping.is_finite() {
            self.damping.clamp(0.85, 0.999)
        } else {
            0.994
        };
        self.breeze_sensitivity = if self.breeze_sensitivity.is_finite() {
            self.breeze_sensitivity.clamp(0.0, 2.0)
        } else {
            0.75
        };
        self.max_swing_deg = if self.max_swing_deg.is_finite() {
            self.max_swing_deg.clamp(5.0, 89.0)
        } else {
            65.0
        };
    }
}

/// A named layout preset containing one or more hanging charms.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct LayoutProfile {
    pub id: String,
    pub name: String,
    pub charms: Vec<CharmProfileEntry>,
}

impl Default for LayoutProfile {
    fn default() -> Self {
        Self {
            id: "default".to_string(),
            name: "Default".to_string(),
            charms: vec![CharmProfileEntry::default()],
        }
    }
}

/// Top-level `profiles.json` persisted configuration store.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct ProfilesStore {
    pub schema_version: u32,
    pub active_profile_id: String,
    pub fullscreen_auto_hide: bool,
    pub profiles: Vec<LayoutProfile>,
}

impl Default for ProfilesStore {
    fn default() -> Self {
        let default_profile = LayoutProfile::default();
        Self {
            schema_version: 1,
            active_profile_id: default_profile.id.clone(),
            fullscreen_auto_hide: true,
            profiles: vec![default_profile],
        }
    }
}

impl ProfilesStore {
    /// Returns the OS-standard path for `profiles.json` (`<config_dir>/Hangiee/profiles.json`).
    pub fn default_path() -> Option<PathBuf> {
        directories::ProjectDirs::from("com", "hangiee", "Hangiee")
            .map(|dirs| dirs.config_dir().join("profiles.json"))
    }

    /// Loads `profiles.json` from `path`, backing up corrupt files before falling back to defaults.
    pub fn load_from_path(path: &Path) -> Self {
        let Ok(raw) = std::fs::read_to_string(path) else {
            return Self::default();
        };
        match serde_json::from_str::<Self>(&raw) {
            Ok(mut store) => {
                store.sanitize();
                store
            }
            Err(err) => {
                log::warn!(
                    "failed to parse {}: {err}; backing up and using defaults",
                    path.display()
                );
                let backup = path.with_extension("corrupt.json.bak");
                let _ = std::fs::copy(path, backup);
                Self::default()
            }
        }
    }

    /// Atomically writes `profiles.json` to `path` with brief Windows sharing-lock retry.
    pub fn save_to_path(&self, path: &Path) -> Result<(), String> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)
                .map_err(|e| format!("failed to create config dir: {e}"))?;
        }
        let json = serde_json::to_string_pretty(self)
            .map_err(|e| format!("failed to serialize profiles.json: {e}"))?;
        let tmp_path = path.with_extension("json.tmp");
        std::fs::write(&tmp_path, json)
            .map_err(|e| format!("failed to write {}: {e}", tmp_path.display()))?;

        let mut last_err = None;
        for attempt in 0..4 {
            match std::fs::rename(&tmp_path, path) {
                Ok(()) => return Ok(()),
                Err(e) if attempt < 3 && e.kind() == std::io::ErrorKind::PermissionDenied => {
                    last_err = Some(e);
                    std::thread::sleep(std::time::Duration::from_millis(15));
                }
                Err(e) => {
                    last_err = Some(e);
                    break;
                }
            }
        }
        let _ = std::fs::remove_file(&tmp_path);
        Err(format!(
            "failed to commit {}: {}",
            path.display(),
            last_err
                .map(|e| e.to_string())
                .unwrap_or_else(|| "unknown error".to_string())
        ))
    }

    /// Ensures valid non-empty profiles, unique profile/charm IDs, and clamped finite fields.
    pub fn sanitize(&mut self) {
        if self.profiles.is_empty() {
            self.profiles.push(LayoutProfile::default());
        }

        let mut seen_profiles = HashSet::new();
        for (p_idx, profile) in self.profiles.iter_mut().enumerate() {
            if profile.name.trim().is_empty() {
                profile.name = format!("Profile {}", p_idx + 1);
            }
            let base_id = if profile.id.trim().is_empty() {
                format!("profile-{}", p_idx + 1)
            } else {
                profile.id.trim().to_string()
            };
            let mut candidate = base_id.clone();
            let mut suffix = 2usize;
            while !seen_profiles.insert(candidate.clone()) {
                candidate = format!("{base_id}-{suffix}");
                suffix += 1;
            }
            profile.id = candidate;

            if profile.charms.is_empty() {
                profile.charms.push(CharmProfileEntry::default());
            }
            let mut seen_charms = HashSet::new();
            for (c_idx, charm) in profile.charms.iter_mut().enumerate() {
                charm.sanitize(&format!("Charm {}", c_idx + 1));
                let base_cid = if charm.id.trim().is_empty() {
                    format!("charm-{}", c_idx + 1)
                } else {
                    charm.id.trim().to_string()
                };
                let mut c_cand = base_cid.clone();
                let mut c_suf = 2usize;
                while !seen_charms.insert(c_cand.clone()) {
                    c_cand = format!("{base_cid}-{c_suf}");
                    c_suf += 1;
                }
                charm.id = c_cand;
            }
        }

        if !self.profiles.iter().any(|p| p.id == self.active_profile_id) {
            self.active_profile_id = self.profiles[0].id.clone();
        }
    }

    /// Returns a reference to the active profile.
    pub fn active_profile(&self) -> &LayoutProfile {
        self.profiles
            .iter()
            .find(|p| p.id == self.active_profile_id)
            .unwrap_or(&self.profiles[0])
    }

    /// Returns a mutable reference to the active profile.
    pub fn active_profile_mut(&mut self) -> &mut LayoutProfile {
        self.sanitize();
        let active_id = self.active_profile_id.clone();
        self.profiles
            .iter_mut()
            .find(|p| p.id == active_id)
            .expect("sanitize guarantees active profile exists")
    }

    /// Switches the active profile by ID, returning `true` if found.
    pub fn select_profile(&mut self, id: &str) -> bool {
        if self.profiles.iter().any(|p| p.id == id) {
            self.active_profile_id = id.to_string();
            true
        } else {
            false
        }
    }

    /// Creates a new profile cloned from the active profile and selects it.
    pub fn duplicate_active_profile(&mut self, new_name: String) -> &LayoutProfile {
        let trimmed = new_name.trim();
        let final_name = if trimmed.is_empty() {
            format!("{} Copy", self.active_profile().name)
        } else {
            trimmed.to_string()
        };
        let id = self.next_profile_id(&final_name);
        let mut cloned = self.active_profile().clone();
        cloned.id = id.clone();
        cloned.name = final_name;
        self.profiles.push(cloned);
        self.active_profile_id = id;
        self.active_profile()
    }

    /// Deletes a profile by ID if more than one profile exists.
    pub fn delete_profile(&mut self, id: &str) -> bool {
        if self.profiles.len() <= 1 {
            return false;
        }
        let before = self.profiles.len();
        self.profiles.retain(|p| p.id != id);
        let removed = self.profiles.len() < before;
        self.sanitize();
        removed
    }

    fn next_profile_id(&self, base_name: &str) -> String {
        let slug: String = base_name
            .chars()
            .filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_')
            .map(|c| c.to_ascii_lowercase())
            .collect();
        let prefix = if slug.is_empty() {
            "profile".to_string()
        } else {
            slug
        };
        let mut idx = 1usize;
        loop {
            let candidate = if idx == 1 {
                prefix.clone()
            } else {
                format!("{prefix}-{idx}")
            };
            if !self.profiles.iter().any(|p| p.id == candidate) {
                return candidate;
            }
            idx += 1;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn profiles_store_roundtrips_json_and_sanitizes() {
        let path = std::env::temp_dir().join("hangiee_test_profiles.json");
        let mut store = ProfilesStore::default();
        store.duplicate_active_profile("  Gaming Setup  ".to_string());
        assert_eq!(store.active_profile().name, "Gaming Setup");

        store.active_profile_mut().charms.push(CharmProfileEntry {
            id: "charm-2".to_string(),
            name: "Side Charm".to_string(),
            monitor_index: 1,
            anchor_mode: AnchorMode::PinAnywhere,
            anchor: [250.0, 180.0],
            sfx_enabled: true,
            ..Default::default()
        });

        store.save_to_path(&path).expect("save profiles.json");
        let loaded = ProfilesStore::load_from_path(&path);
        let _ = std::fs::remove_file(&path);

        assert_eq!(loaded.profiles.len(), 2);
        assert_eq!(loaded.active_profile().charms.len(), 2);
        assert_eq!(
            loaded.active_profile().charms[1].anchor_mode,
            AnchorMode::PinAnywhere
        );
        assert!(loaded.active_profile().charms[1].sfx_enabled);
        assert!(!loaded.active_profile().charms[0].sfx_enabled);
    }

    #[test]
    fn sanitize_deduplicates_ids_and_repairs_nan_and_bounds() {
        let mut store = ProfilesStore::default();
        store.profiles.push(LayoutProfile::default());
        store.profiles[1].charms.push(CharmProfileEntry {
            id: "charm-1".to_string(),
            anchor: [f32::NAN, f32::INFINITY],
            chain_links: 999_999,
            scale: -5.0,
            ..Default::default()
        });
        store.sanitize();

        assert_ne!(store.profiles[0].id, store.profiles[1].id);
        let c = &store.profiles[1].charms[1];
        assert_ne!(c.id, store.profiles[1].charms[0].id);
        assert!(c.anchor[0].is_finite() && c.anchor[1].is_finite());
        assert_eq!(c.chain_links, 24);
        assert_eq!(c.scale, 0.25);
    }

    #[test]
    fn delete_profile_never_leaves_empty_store() {
        let mut store = ProfilesStore::default();
        assert!(!store.delete_profile("default"));
        store.duplicate_active_profile("Alt".to_string());
        assert_eq!(store.profiles.len(), 2);
        assert!(store.delete_profile("alt"));
        assert_eq!(store.profiles.len(), 1);
    }
}
