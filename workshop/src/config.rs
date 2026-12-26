use serde::{Deserialize, Serialize};
use std::path::PathBuf;

use crate::parser::WALLPAPER_ENGINE_APP_ID;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum FolderNaming {
    /// Save as `<output>\<Exact Wallpaper Title>` (collision-safe)
    #[default]
    TitleOnly,
    /// Save as `<output>\<Sanitized Title> (<item_id>)`
    TitleAndId,
    /// Save as `<output>\<item_id>`
    IdOnly,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct AppConfig {
    pub save_dir: String,
    pub steamcmd_path: Option<String>,
    pub default_app_id: String,
    pub folder_naming: FolderNaming,
    pub keep_steamcmd_cache: bool,
    pub steam_username: Option<String>,
    pub window_width: i32,
    pub window_height: i32,
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            save_dir: default_save_dir().to_string_lossy().to_string(),
            steamcmd_path: None,
            default_app_id: WALLPAPER_ENGINE_APP_ID.to_string(),
            folder_naming: FolderNaming::TitleOnly,
            keep_steamcmd_cache: false,
            steam_username: None,
            window_width: 1240,
            window_height: 850,
        }
    }
}

pub fn app_data_dir() -> PathBuf {
    std::env::current_exe()
        .unwrap()
        .parent()
        .unwrap()
        .to_path_buf()
}
pub fn default_save_dir() -> PathBuf {
    app_data_dir().parent().unwrap().join("wallpapers")
}
pub fn config_path() -> PathBuf {
    app_data_dir().join("library.json")
}

impl AppConfig {
    pub fn load() -> Self {
        let path = config_path();
        if let Ok(content) = std::fs::read_to_string(&path) {
            if let Ok(mut cfg) = serde_json::from_str::<AppConfig>(&content) {
                cfg.default_app_id = WALLPAPER_ENGINE_APP_ID.into();
                cfg.save_dir = default_save_dir().to_string_lossy().into_owned();
                cfg.steamcmd_path = None;
                cfg.keep_steamcmd_cache = false;
                cfg.steam_username = None;
                cfg.window_width = cfg.window_width.clamp(700, 3840);
                cfg.window_height = cfg.window_height.clamp(540, 2160);
                return cfg;
            }
        }
        Self::default()
    }

    pub fn save(&self) {
        let path = config_path();
        if let Some(parent) = path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        if let Ok(json) = serde_json::to_string_pretty(self) {
            let _ = std::fs::write(&path, json);
        }
    }

    pub fn save_path_buf(&self) -> PathBuf {
        PathBuf::from(&self.save_dir)
    }
}
