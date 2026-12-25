use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fs;
use std::path::PathBuf;

pub const MIN_VOLUME: f32 = 0.0;
pub const DEFAULT_VOLUME: f32 = 1.0;
pub const MAX_VOLUME: f32 = 1.5;

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq)]
pub struct AppVolumePref {
    pub volume: f32,
    pub muted: bool,
}

impl Default for AppVolumePref {
    fn default() -> Self {
        Self {
            volume: DEFAULT_VOLUME,
            muted: false,
        }
    }
}

impl AppVolumePref {
    pub fn clamped(volume: f32, muted: bool) -> Self {
        Self {
            volume: volume.clamp(MIN_VOLUME, MAX_VOLUME),
            muted,
        }
    }

    /// Returns true if this preference requires a Core Audio Process Tap.
    /// When false (100% and unmuted), zero audio processing overhead is needed.
    pub fn needs_tap(&self) -> bool {
        self.muted || (self.volume - DEFAULT_VOLUME).abs() >= 0.005
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct MixerConfig {
    #[serde(default)]
    pub apps: HashMap<String, AppVolumePref>,
}

impl MixerConfig {
    pub fn config_path() -> Option<PathBuf> {
        let home = std::env::var_os("HOME")?;
        Some(
            PathBuf::from(home)
                .join("Library")
                .join("Application Support")
                .join("FeatherMixer")
                .join("config.json"),
        )
    }

    pub fn load() -> Self {
        let Some(path) = Self::config_path() else {
            return Self::default();
        };
        let Ok(raw) = fs::read_to_string(path) else {
            return Self::default();
        };
        serde_json::from_str(&raw).unwrap_or_default()
    }

    pub fn save(&self) {
        let Some(path) = Self::config_path() else {
            return;
        };
        if let Some(parent) = path.parent() {
            let _ = fs::create_dir_all(parent);
        }
        if let Ok(json) = serde_json::to_string_pretty(self) {
            let _ = fs::write(path, json);
        }
    }

    pub fn get(&self, app_key: &str) -> AppVolumePref {
        self.apps.get(app_key).copied().unwrap_or_default()
    }

    pub fn set(&mut self, app_key: &str, pref: AppVolumePref) {
        if pref.needs_tap() {
            self.apps.insert(app_key.to_string(), pref);
        } else {
            self.apps.remove(app_key);
        }
    }

    pub fn reset_all(&mut self) {
        self.apps.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn needs_tap_only_when_modified() {
        assert!(!AppVolumePref::default().needs_tap());
        assert!(!AppVolumePref::clamped(1.002, false).needs_tap());
        assert!(AppVolumePref::clamped(0.5, false).needs_tap());
        assert!(AppVolumePref::clamped(1.25, false).needs_tap());
        assert!(AppVolumePref::clamped(1.0, true).needs_tap());
    }

    #[test]
    fn config_removes_default_entries() {
        let mut cfg = MixerConfig::default();
        cfg.set("com.apple.Safari", AppVolumePref::clamped(0.4, false));
        assert!(cfg.apps.contains_key("com.apple.Safari"));

        cfg.set("com.apple.Safari", AppVolumePref::clamped(1.0, false));
        assert!(!cfg.apps.contains_key("com.apple.Safari"));
    }
}
