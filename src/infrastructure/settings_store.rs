use crate::domain::{AppSettings, SettingsPort};
use std::fs;
use std::path::PathBuf;

fn settings_path() -> Option<PathBuf> {
    let appdata = std::env::var_os("APPDATA")?;
    Some(PathBuf::from(appdata).join("Auri").join("settings.json"))
}

pub struct JsonSettingsStore;

impl JsonSettingsStore {
    pub fn new() -> Self {
        Self
    }
}

impl SettingsPort for JsonSettingsStore {
    fn load(&self) -> AppSettings {
        let Some(path) = settings_path() else {
            return AppSettings::default();
        };
        fs::read_to_string(path)
            .map(|raw| AppSettings::from_json_str(&raw))
            .unwrap_or_default()
    }

    fn save(&self, settings: &AppSettings) {
        let Some(path) = settings_path() else {
            return;
        };
        if let Some(parent) = path.parent() {
            let _ = fs::create_dir_all(parent);
        }
        let clamped = settings.clone().clamped();
        if let Ok(json) = serde_json::to_string_pretty(&clamped) {
            let _ = fs::write(path, json);
        }
    }
}
