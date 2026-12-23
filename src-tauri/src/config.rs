use std::fmt;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use serde::{Deserialize, Serialize};

use crate::prayer::{CalculationMethod, PrayerAdjustments};

pub const CONFIG_FILE_NAME: &str = "config.json";
pub const DEFAULT_CITY_NAME: &str = "Jakarta";
pub const DEFAULT_LATITUDE: f64 = -6.2088;
pub const DEFAULT_LONGITUDE: f64 = 106.8456;
pub const DEFAULT_PRE_AZAN_MINUTES: u16 = 10;
pub const DEFAULT_AZAN_SOUND_ENABLED: bool = true;
pub const DEFAULT_AUTOSTART_ENABLED: bool = true;

pub const MAX_CITY_NAME_LEN: usize = 120;
pub const MAX_PRAYER_OFFSET_MINUTES: i64 = 60;
pub const MAX_PRE_AZAN_MINUTES: u16 = 60;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AppConfig {
    pub city_name: String,
    pub latitude: f64,
    pub longitude: f64,
    #[serde(default)]
    pub calculation_method: CalculationMethod,
    #[serde(default)]
    pub prayer_offsets: PrayerAdjustments,
    #[serde(default = "default_pre_azan_minutes")]
    pub pre_azan_reminder_minutes: u16,
    #[serde(default = "default_azan_sound_enabled")]
    pub azan_sound_enabled: bool,
    #[serde(default = "default_autostart_enabled")]
    pub autostart_enabled: bool,
}

fn default_pre_azan_minutes() -> u16 {
    DEFAULT_PRE_AZAN_MINUTES
}

fn default_azan_sound_enabled() -> bool {
    DEFAULT_AZAN_SOUND_ENABLED
}

fn default_autostart_enabled() -> bool {
    DEFAULT_AUTOSTART_ENABLED
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            city_name: DEFAULT_CITY_NAME.to_string(),
            latitude: DEFAULT_LATITUDE,
            longitude: DEFAULT_LONGITUDE,
            calculation_method: CalculationMethod::KemenagRi,
            prayer_offsets: PrayerAdjustments::default(),
            pre_azan_reminder_minutes: DEFAULT_PRE_AZAN_MINUTES,
            azan_sound_enabled: DEFAULT_AZAN_SOUND_ENABLED,
            autostart_enabled: DEFAULT_AUTOSTART_ENABLED,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ConfigError {
    Validation(String),
    Io(String),
    Serialization(String),
}

impl fmt::Display for ConfigError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Validation(msg) => write!(f, "invalid config: {msg}"),
            Self::Io(msg) => write!(f, "config I/O error: {msg}"),
            Self::Serialization(msg) => write!(f, "config serialization error: {msg}"),
        }
    }
}

impl std::error::Error for ConfigError {}

/// Validates and normalizes `AppConfig` values before saving or accepting from disk.
pub fn validate_and_normalize_config(mut config: AppConfig) -> Result<AppConfig, ConfigError> {
    let trimmed_city = config.city_name.trim().to_string();
    if trimmed_city.is_empty() {
        return Err(ConfigError::Validation(
            "city_name must not be empty".to_string(),
        ));
    }
    if trimmed_city.chars().count() > MAX_CITY_NAME_LEN {
        return Err(ConfigError::Validation(format!(
            "city_name exceeds maximum length of {MAX_CITY_NAME_LEN} characters"
        )));
    }
    config.city_name = trimmed_city;

    if !config.latitude.is_finite() || !(-90.0..=90.0).contains(&config.latitude) {
        return Err(ConfigError::Validation(
            "latitude must be a finite number in [-90, 90]".to_string(),
        ));
    }

    if !config.longitude.is_finite() || !(-180.0..=180.0).contains(&config.longitude) {
        return Err(ConfigError::Validation(
            "longitude must be a finite number in [-180, 180]".to_string(),
        ));
    }

    if config.latitude.abs() < 1e-6 && config.longitude.abs() < 1e-6 {
        return Err(ConfigError::Validation(
            "coordinates (0, 0) are not a valid location".to_string(),
        ));
    }

    let offsets = [
        ("subuh", config.prayer_offsets.subuh),
        ("syuruq", config.prayer_offsets.syuruq),
        ("dzuhur", config.prayer_offsets.dzuhur),
        ("ashar", config.prayer_offsets.ashar),
        ("maghrib", config.prayer_offsets.maghrib),
        ("isya", config.prayer_offsets.isya),
    ];
    for (name, minutes) in offsets {
        if !(-MAX_PRAYER_OFFSET_MINUTES..=MAX_PRAYER_OFFSET_MINUTES).contains(&minutes) {
            return Err(ConfigError::Validation(format!(
                "prayer offset for {name} ({minutes}m) must be in [-{MAX_PRAYER_OFFSET_MINUTES}, {MAX_PRAYER_OFFSET_MINUTES}]"
            )));
        }
    }

    if config.pre_azan_reminder_minutes > MAX_PRE_AZAN_MINUTES {
        return Err(ConfigError::Validation(format!(
            "pre_azan_reminder_minutes ({}) must be in [0, {MAX_PRE_AZAN_MINUTES}]",
            config.pre_azan_reminder_minutes
        )));
    }

    Ok(config)
}

#[derive(Debug)]
pub struct ConfigStore {
    path: PathBuf,
    current: AppConfig,
}

impl ConfigStore {
    /// Loads `config.json` from `path`. If missing, unreadable, malformed JSON, or invalid,
    /// falls back to `AppConfig::default()` and persists it safely to `path`.
    pub fn load_or_init(path: PathBuf) -> Self {
        if let Ok(raw) = fs::read_to_string(&path) {
            if let Ok(parsed) = serde_json::from_str::<AppConfig>(&raw) {
                if let Ok(valid) = validate_and_normalize_config(parsed) {
                    return Self {
                        path,
                        current: valid,
                    };
                }
            }
        }

        let default_config = AppConfig::default();
        let _ = write_config_atomic(&path, &default_config);
        Self {
            path,
            current: default_config,
        }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn get(&self) -> AppConfig {
        self.current.clone()
    }

    pub fn save(&mut self, next: AppConfig) -> Result<AppConfig, ConfigError> {
        let validated = validate_and_normalize_config(next)?;
        write_config_atomic(&self.path, &validated)?;
        self.current = validated.clone();
        Ok(validated)
    }

    pub fn reset_default(&mut self) -> Result<AppConfig, ConfigError> {
        self.save(AppConfig::default())
    }
}

fn write_config_atomic(path: &Path, config: &AppConfig) -> Result<(), ConfigError> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)
            .map_err(|err| ConfigError::Io(format!("failed to create config dir: {err}")))?;
    }

    let serialized = serde_json::to_string_pretty(config)
        .map_err(|err| ConfigError::Serialization(err.to_string()))?;

    let tmp_path = path.with_extension("json.tmp");
    fs::write(&tmp_path, serialized)
        .map_err(|err| ConfigError::Io(format!("failed to write temp config: {err}")))?;

    // On Windows, fs::rename fails if the destination file already exists,
    // so replace safely if rename returns an error.
    if fs::rename(&tmp_path, path).is_err() {
        if path.exists() {
            let _ = fs::remove_file(path);
        }
        fs::rename(&tmp_path, path)
            .map_err(|err| ConfigError::Io(format!("failed to replace config file: {err}")))?;
    }

    Ok(())
}

pub type SharedConfigState = Arc<Mutex<ConfigStore>>;

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn temp_config_path(test_name: &str) -> PathBuf {
        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        std::env::temp_dir()
            .join(format!("notch_prayer_cfg_{test_name}_{nonce}"))
            .join(CONFIG_FILE_NAME)
    }

    fn cleanup_temp(path: &Path) {
        if let Some(parent) = path.parent() {
            let _ = fs::remove_dir_all(parent);
        }
    }

    #[test]
    fn creates_default_config_file_on_first_run() {
        let path = temp_config_path("first_run");
        assert!(!path.exists());

        let store = ConfigStore::load_or_init(path.clone());
        assert!(path.exists(), "default config.json must be created");
        assert_eq!(store.get(), AppConfig::default());

        let raw = fs::read_to_string(&path).expect("config file must be readable");
        let parsed: AppConfig = serde_json::from_str(&raw).expect("valid JSON");
        assert_eq!(parsed, AppConfig::default());

        cleanup_temp(&path);
    }

    #[test]
    fn persists_location_and_toggle_changes_across_restart() {
        let path = temp_config_path("persist_restart");
        let mut store = ConfigStore::load_or_init(path.clone());

        let updated = AppConfig {
            city_name: "  Bandung  ".to_string(),
            latitude: -6.9175,
            longitude: 107.6191,
            calculation_method: CalculationMethod::KemenagRi,
            prayer_offsets: PrayerAdjustments {
                subuh: 1,
                syuruq: 0,
                dzuhur: 2,
                ashar: -1,
                maghrib: 0,
                isya: 3,
            },
            pre_azan_reminder_minutes: 15,
            azan_sound_enabled: false,
            autostart_enabled: false,
        };

        let saved = store.save(updated).expect("valid config must save");
        assert_eq!(saved.city_name, "Bandung");
        assert!(!saved.azan_sound_enabled);
        assert!(!saved.autostart_enabled);
        assert_eq!(saved.pre_azan_reminder_minutes, 15);

        // Simulate restart by loading a fresh store from the same path.
        let reloaded = ConfigStore::load_or_init(path.clone());
        assert_eq!(reloaded.get(), saved);

        cleanup_temp(&path);
    }

    #[test]
    fn recovers_safely_with_defaults_when_file_is_corrupt_or_invalid() {
        let path = temp_config_path("corrupt_recovery");
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, "{ invalid json !!!").unwrap();

        let store = ConfigStore::load_or_init(path.clone());
        assert_eq!(store.get(), AppConfig::default());

        // Also verify recovery when JSON syntax is valid but values are invalid.
        fs::write(
            &path,
            r#"{"city_name":"","latitude":999.0,"longitude":106.8,"pre_azan_reminder_minutes":200}"#,
        )
        .unwrap();
        let store_invalid = ConfigStore::load_or_init(path.clone());
        assert_eq!(store_invalid.get(), AppConfig::default());

        cleanup_temp(&path);
    }

    #[test]
    fn rejects_invalid_config_updates_without_overwriting_valid_state() {
        let path = temp_config_path("reject_invalid");
        let mut store = ConfigStore::load_or_init(path.clone());
        let initial = store.get();

        let mut bad_city = initial.clone();
        bad_city.city_name = "   ".to_string();
        assert!(matches!(store.save(bad_city), Err(ConfigError::Validation(_))));

        let mut bad_coords = initial.clone();
        bad_coords.latitude = 0.0;
        bad_coords.longitude = 0.0;
        assert!(matches!(store.save(bad_coords), Err(ConfigError::Validation(_))));

        let mut bad_offset = initial.clone();
        bad_offset.prayer_offsets.maghrib = 90;
        assert!(matches!(store.save(bad_offset), Err(ConfigError::Validation(_))));

        let mut bad_reminder = initial.clone();
        bad_reminder.pre_azan_reminder_minutes = 61;
        assert!(matches!(
            store.save(bad_reminder),
            Err(ConfigError::Validation(_))
        ));

        assert_eq!(store.get(), initial);
        cleanup_temp(&path);
    }
}
