use serde::{Deserialize, Serialize};
use std::path::PathBuf;

use crate::parser::WALLPAPER_ENGINE_APP_ID;

pub const MIN_WINDOW_WIDTH: i32 = 720;
pub const MIN_WINDOW_HEIGHT: i32 = 560;
pub const DEFAULT_WINDOW_WIDTH: i32 = 1240;
pub const DEFAULT_WINDOW_HEIGHT: i32 = 850;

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
    pub window_x: Option<i32>,
    pub window_y: Option<i32>,
    pub window_maximized: Option<bool>,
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
            window_width: DEFAULT_WINDOW_WIDTH,
            window_height: DEFAULT_WINDOW_HEIGHT,
            window_x: None,
            window_y: None,
            window_maximized: None,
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

/// Clamp a saved window rect against a monitor work area `(left, top, right, bottom)`
/// so the window never opens off-screen, oversized, or smaller than the minimum size.
pub fn clamp_window_rect(
    x: i32,
    y: i32,
    w: i32,
    h: i32,
    work: (i32, i32, i32, i32),
) -> (i32, i32, i32, i32) {
    let (wl, wt, wr, wb) = work;
    let work_w = (wr - wl).max(MIN_WINDOW_WIDTH);
    let work_h = (wb - wt).max(MIN_WINDOW_HEIGHT);
    let cw = w.clamp(MIN_WINDOW_WIDTH, work_w);
    let ch = h.clamp(MIN_WINDOW_HEIGHT, work_h);
    let max_x = (wr - cw).max(wl);
    let max_y = (wb - ch).max(wt);
    let cx = x.clamp(wl, max_x);
    let cy = y.clamp(wt, max_y);
    (cx, cy, cw, ch)
}

/// Center a window of size `(w, h)` inside a monitor work area `(left, top, right, bottom)`.
pub fn centered_window_rect(
    w: i32,
    h: i32,
    work: (i32, i32, i32, i32),
) -> (i32, i32, i32, i32) {
    let (wl, wt, wr, wb) = work;
    let work_w = (wr - wl).max(MIN_WINDOW_WIDTH);
    let work_h = (wb - wt).max(MIN_WINDOW_HEIGHT);
    let cw = w.clamp(MIN_WINDOW_WIDTH, work_w);
    let ch = h.clamp(MIN_WINDOW_HEIGHT, work_h);
    let cx = wl + (work_w - cw) / 2;
    let cy = wt + (work_h - ch) / 2;
    (cx, cy, cw, ch)
}

impl AppConfig {
    pub fn has_saved_bounds(&self) -> bool {
        self.window_x.is_some() && self.window_y.is_some() && self.window_maximized.is_some()
    }

    pub fn load() -> Self {
        let path = config_path();
        if let Ok(content) = std::fs::read_to_string(&path) {
            if let Ok(mut cfg) = serde_json::from_str::<AppConfig>(&content) {
                cfg.default_app_id = WALLPAPER_ENGINE_APP_ID.into();
                cfg.save_dir = default_save_dir().to_string_lossy().into_owned();
                cfg.steamcmd_path = None;
                cfg.keep_steamcmd_cache = false;
                cfg.steam_username = None;
                cfg.window_width = cfg.window_width.clamp(MIN_WINDOW_WIDTH, 3840);
                cfg.window_height = cfg.window_height.clamp(MIN_WINDOW_HEIGHT, 2160);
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clamp_keeps_valid_window_unchanged() {
        assert_eq!(
            clamp_window_rect(120, 80, 1240, 850, (0, 0, 1920, 1032)),
            (120, 80, 1240, 850)
        );
    }

    #[test]
    fn clamp_pulls_offscreen_and_oversized_window_into_work_area() {
        assert_eq!(
            clamp_window_rect(2500, -200, 1936, 1048, (0, 0, 1920, 1032)),
            (0, 0, 1920, 1032)
        );
        assert_eq!(
            clamp_window_rect(-400, 900, 800, 600, (0, 0, 1920, 1032)),
            (0, 432, 800, 600)
        );
    }

    #[test]
    fn clamp_enforces_minimum_dimensions() {
        assert_eq!(
            clamp_window_rect(50, 50, 300, 200, (0, 0, 1920, 1032)),
            (50, 50, MIN_WINDOW_WIDTH, MIN_WINDOW_HEIGHT)
        );
    }

    #[test]
    fn centered_rect_centers_inside_work_area() {
        assert_eq!(
            centered_window_rect(1240, 850, (0, 0, 1920, 1032)),
            (340, 91, 1240, 850)
        );
    }

    #[test]
    fn legacy_library_json_without_position_reports_no_saved_bounds() {
        let json = r#"{"window_width": 1936, "window_height": 1048}"#;
        let cfg: AppConfig = serde_json::from_str(json).unwrap();
        assert!(!cfg.has_saved_bounds());
        assert_eq!(cfg.window_x, None);
        assert_eq!(cfg.window_y, None);
        assert_eq!(cfg.window_maximized, None);
    }
}
