use crate::domain::{AppSettings, SettingsPort};
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

fn settings_path() -> Option<PathBuf> {
    let appdata = std::env::var_os("APPDATA")?;
    Some(PathBuf::from(appdata).join("Auri").join("settings.json"))
}

/// Reads settings; a file that cannot be parsed is copied aside before defaults are used,
/// so the next save does not destroy it.
fn load_from(path: &Path) -> AppSettings {
    let Ok(raw) = fs::read_to_string(path) else {
        return AppSettings::default();
    };
    AppSettings::try_from_json_str(&raw).unwrap_or_else(|| {
        let _ = fs::copy(path, path.with_extension("json.broken"));
        AppSettings::default()
    })
}

/// Writes a temp file in the same folder and renames it over the original, so a crash
/// mid-write leaves the old file intact.
fn save_to(path: &Path, settings: &AppSettings) -> std::io::Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let json = serde_json::to_string_pretty(&settings.clone().clamped())?;
    let tmp = path.with_extension("json.tmp");
    {
        let mut file = fs::File::create(&tmp)?;
        file.write_all(json.as_bytes())?;
        file.sync_all()?;
    }
    fs::rename(&tmp, path)
}

pub struct JsonSettingsStore;

impl JsonSettingsStore {
    pub fn new() -> Self {
        Self
    }
}

impl SettingsPort for JsonSettingsStore {
    fn load(&self) -> AppSettings {
        settings_path().map(|p| load_from(&p)).unwrap_or_default()
    }

    fn save(&self, settings: &AppSettings) {
        if let Some(path) = settings_path() {
            let _ = save_to(&path, settings);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("auri-settings-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn save_replaces_the_file_and_leaves_no_temp() {
        let dir = temp_dir("save");
        let path = dir.join("settings.json");
        fs::write(&path, "{\"offset_ms\": 1}").unwrap();
        let settings = AppSettings {
            offset_ms: 250,
            ..AppSettings::default()
        };
        save_to(&path, &settings).unwrap();
        assert_eq!(load_from(&path).offset_ms, 250);
        assert!(!dir.join("settings.json.tmp").exists());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn unparsable_file_is_kept_aside() {
        let dir = temp_dir("broken");
        let path = dir.join("settings.json");
        fs::write(&path, "{\"offset_ms\": 25").unwrap();
        assert_eq!(load_from(&path).offset_ms, AppSettings::default().offset_ms);
        let kept = fs::read_to_string(dir.join("settings.json.broken")).unwrap();
        assert_eq!(kept, "{\"offset_ms\": 25");
        let _ = fs::remove_dir_all(&dir);
    }
}
