//! High-definition PNG mascot sprite-pack metadata and safe path helpers.
//!
//! Kept in its own module so upstream config updates merge without conflicts.

use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
};

use serde::{Deserialize, Serialize};

/// Default built-in HD mascot pack identifier.
pub const DEFAULT_MASCOT_PACK: &str = "gemini";

/// Maximum length of a mascot pack identifier (also used as its folder name).
const MAX_PACK_ID: usize = 48;

/// Normalized pack manifest (`pack.json`) shared by embedded and user-installed
/// HD mascot packs.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MascotPackManifest {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub names: BTreeMap<String, String>,
    /// Target height in logical pixels (at 100% DPI) when standing on the Dock.
    #[serde(default = "default_dock_height")]
    pub dock_height: f32,
    /// Fraction of menu bar height used when walking inside the menu bar.
    #[serde(default = "default_bar_height_ratio")]
    pub bar_height_ratio: f32,
    /// Optional hex color (`#rrggbb`) for rig hands in workout mode.
    #[serde(default)]
    pub hand_color: Option<String>,
    /// Optional CSS background for Settings card preview.
    #[serde(default)]
    pub backdrop: Option<String>,
    pub poses: MascotPackPoses,
    #[serde(default)]
    pub bar_poses: Option<MascotPackPoses>,
    #[serde(default)]
    pub groove: MascotPackGroove,
    #[serde(default)]
    pub workout: MascotPackWorkout,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MascotPackPoses {
    pub neutral: String,
    #[serde(default)]
    pub neutral_step: Option<String>,
    #[serde(default)]
    pub happy: Option<String>,
    #[serde(default)]
    pub happy_step: Option<String>,
    #[serde(default)]
    pub love: Option<String>,
    #[serde(default)]
    pub love_step: Option<String>,
    #[serde(default)]
    pub sad: Option<String>,
    #[serde(default)]
    pub sad_step: Option<String>,
    #[serde(default)]
    pub sleep: Option<String>,
    #[serde(default)]
    pub sleep_step: Option<String>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum MascotPackGrooveMode {
    /// Nod/sway happily without dropping pixel sunglasses over HD art.
    #[default]
    None,
    /// Drop a custom HD prop PNG (`prop` / optional `glint`).
    Prop,
    /// Use Muelle's built-in pixel-art sunglasses.
    Pixel,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MascotPackGroove {
    #[serde(default)]
    pub mode: MascotPackGrooveMode,
    #[serde(default)]
    pub prop: Option<String>,
    #[serde(default)]
    pub glint: Option<String>,
    /// `"happy"` or `"sleep"` (defaults to `"happy"`).
    #[serde(default)]
    pub face: Option<String>,
    #[serde(default)]
    pub sways: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum MascotPackWorkoutMode {
    /// Animate using HD sprite poses (squat/bounce/cheer) without pixel vector arms.
    #[default]
    Sprites,
    /// Use Muelle's vector barbell + arms aligned with normalized landmarks.
    Rig,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MascotPackWorkout {
    #[serde(default)]
    pub mode: MascotPackWorkoutMode,
    #[serde(default)]
    pub shoulders: Option<[[f32; 2]; 2]>,
    #[serde(default)]
    pub grips: Option<[f32; 2]>,
    #[serde(default)]
    pub low: Option<f32>,
    #[serde(default)]
    pub high: Option<f32>,
    #[serde(default)]
    pub bar_width: Option<f32>,
    #[serde(default)]
    pub plate_height: Option<f32>,
    #[serde(default)]
    pub arm_thickness: Option<f32>,
}

const fn default_dock_height() -> f32 {
    88.0
}

const fn default_bar_height_ratio() -> f32 {
    0.88
}

impl MascotPackManifest {
    /// Clamps numeric parameters to safe visual ranges.
    #[must_use]
    pub fn sanitized(mut self) -> Self {
        self.dock_height = self.dock_height.clamp(40.0, 180.0);
        self.bar_height_ratio = self.bar_height_ratio.clamp(0.55, 0.96);
        self
    }

    /// Parses `#rrggbb` `hand_color` when present and valid.
    #[must_use]
    pub fn hand_rgb(&self) -> Option<[u8; 3]> {
        let hex = self.hand_color.as_deref()?.strip_prefix('#')?;
        if hex.len() != 6 {
            return None;
        }
        let [_, r, g, b] = u32::from_str_radix(hex, 16).ok()?.to_be_bytes();
        Some([r, g, b])
    }

    /// Localized display name for a BCP-47 / Muelle language code (`"zh"`, `"en"`, ...).
    #[must_use]
    pub fn localized_name(&self, lang: &str) -> &str {
        if let Some(exact) = self.names.get(lang) {
            return exact;
        }
        if let Some((base, _)) = lang.split_once('-')
            && let Some(fallback) = self.names.get(base)
        {
            return fallback;
        }
        &self.name
    }
}

/// Validates and normalizes a mascot pack id so it can never escape its folder.
#[must_use]
pub fn sanitize_mascot_pack_id(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.len() > MAX_PACK_ID {
        return None;
    }
    if trimmed.starts_with('.') || trimmed.contains("..") {
        return None;
    }
    if !trimmed
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_'))
    {
        return None;
    }
    Some(trimmed.to_ascii_lowercase())
}

/// Validates a relative asset path inside a pack folder (rejects traversal & absolute paths).
#[must_use]
pub fn safe_pack_asset_path(pack_dir: &Path, relative: &str) -> Option<PathBuf> {
    let rel = Path::new(relative);
    if rel.is_absolute() {
        return None;
    }
    let mut clean = PathBuf::new();
    for component in rel.components() {
        match component {
            std::path::Component::Normal(part) => clean.push(part),
            _ => return None,
        }
    }
    if clean.as_os_str().is_empty() {
        return None;
    }
    Some(pack_dir.join(clean))
}

/// Folder where user-installed HD mascot packs live (`%APPDATA%\Muelle\mascot-packs`).
#[must_use]
pub fn mascot_packs_dir() -> PathBuf {
    crate::default_path().parent().map_or_else(
        || PathBuf::from("mascot-packs"),
        |dir| dir.join("mascot-packs"),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pack_id_sanitization_rejects_traversal_and_accepts_slugs() {
        assert_eq!(sanitize_mascot_pack_id("Gemini"), Some("gemini".into()));
        assert_eq!(
            sanitize_mascot_pack_id("  my_pet-01 "),
            Some("my_pet-01".into())
        );
        assert_eq!(sanitize_mascot_pack_id(""), None);
        assert_eq!(sanitize_mascot_pack_id("../evil"), None);
        assert_eq!(sanitize_mascot_pack_id("a/b"), None);
        assert_eq!(sanitize_mascot_pack_id("a\\b"), None);
        assert_eq!(sanitize_mascot_pack_id(".hidden"), None);
    }

    #[test]
    fn safe_asset_path_blocks_escape() {
        let base = Path::new("packs/demo");
        assert_eq!(
            safe_pack_asset_path(base, "bar/neutral.png"),
            Some(base.join("bar").join("neutral.png"))
        );
        assert_eq!(safe_pack_asset_path(base, "../secret.png"), None);
        assert_eq!(safe_pack_asset_path(base, "/abs.png"), None);
    }

    #[test]
    fn manifest_round_trips_and_sanitizes_bounds() -> Result<(), serde_json::Error> {
        let raw = r##"{
            "id": "gemini",
            "name": "Gemini",
            "names": { "zh": "Gemini娘 哈基米" },
            "dockHeight": 999,
            "handColor": "#ffe4d2",
            "poses": { "neutral": "neutral.png", "happy": "happy.png" }
        }"##;
        let manifest = serde_json::from_str::<MascotPackManifest>(raw)?.sanitized();
        assert_eq!(manifest.dock_height, 180.0);
        assert_eq!(manifest.hand_rgb(), Some([0xff, 0xe4, 0xd2]));
        assert_eq!(manifest.localized_name("zh-CN"), "Gemini娘 哈基米");
        assert_eq!(manifest.localized_name("fr"), "Gemini");
        Ok(())
    }
}
