use serde::Deserialize;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone)]
pub struct WallpaperEntry {
    pub folder: PathBuf,
    pub item_id: String,
    pub title: String,
    pub wallpaper_type: String,
    pub main_file: Option<PathBuf>,
    pub preview_file: Option<PathBuf>,
    pub description: String,
    pub tags: Vec<String>,
    pub size_bytes: u64,
    pub is_from_cache: bool,
}

#[derive(Debug, Deserialize)]
struct ProjectJson {
    title: Option<String>,
    #[serde(rename = "type")]
    item_type: Option<String>,
    file: Option<String>,
    preview: Option<String>,
    description: Option<String>,
    tags: Option<Vec<String>>,
    workshopid: Option<serde_json::Value>,
}

/// Scans a directory for wallpaper folders (either direct child folders containing project.json /
/// media files, or numeric Workshop ID folders).
pub fn scan_directory(root: &Path, is_from_cache: bool) -> Vec<WallpaperEntry> {
    let mut entries = Vec::new();
    let Ok(rd) = std::fs::read_dir(root) else {
        return entries;
    };

    for item in rd.flatten() {
        let path = item.path();
        if !path.is_dir() {
            continue;
        }
        let dir_name = item.file_name().to_string_lossy().to_string();
        if dir_name.starts_with('.') {
            continue;
        }
        if let Some(entry) = inspect_wallpaper_folder(&path, is_from_cache) {
            entries.push(entry);
        }
    }

    entries.sort_by(|a, b| b.modified_key().cmp(&a.modified_key()));
    entries
}

impl WallpaperEntry {
    pub fn matches_item(&self, id: &str, title: &str, bytes: u64) -> bool {
        !self.is_from_cache
            && if self.item_id.is_empty() {
                bytes > 0 && self.size_bytes == bytes && self.title == title
            } else {
                self.item_id == id
            }
    }
    fn modified_key(&self) -> u64 {
        std::fs::metadata(&self.folder)
            .and_then(|m| m.modified())
            .ok()
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .map(|d| d.as_secs())
            .unwrap_or(0)
    }
}

pub fn inspect_wallpaper_folder(folder: &Path, is_from_cache: bool) -> Option<WallpaperEntry> {
    let project_path = folder.join("project.json");
    let folder_name = folder
        .file_name()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_default();

    let mut item_id = std::fs::read_to_string(folder.join(".luma-id"))
        .ok()
        .filter(|id| id.bytes().all(|b| b.is_ascii_digit()))
        .or_else(|| extract_id_from_folder_name(&folder_name))
        .unwrap_or_default();
    let mut title = folder_name.clone();
    let mut wallpaper_type = String::new();
    let mut main_file: Option<PathBuf> = None;
    let mut preview_file: Option<PathBuf> = None;
    let mut description = String::new();
    let mut tags = Vec::new();

    if project_path.is_file() {
        if let Ok(raw) = std::fs::read_to_string(&project_path) {
            let trimmed = raw.strip_prefix('\u{feff}').unwrap_or(&raw);
            if let Ok(proj) = serde_json::from_str::<ProjectJson>(trimmed) {
                if let Some(t) = proj.title.filter(|s| !s.trim().is_empty()) {
                    title = t.trim().to_string();
                }
                if let Some(ty) = proj.item_type.filter(|s| !s.trim().is_empty()) {
                    wallpaper_type = ty.trim().to_string();
                }
                if let Some(f) = proj.file.filter(|s| !s.trim().is_empty()) {
                    let candidate = folder.join(&f);
                    if candidate.is_file()
                        && candidate
                            .canonicalize()
                            .ok()
                            .zip(folder.canonicalize().ok())
                            .is_some_and(|(f, r)| f.starts_with(r))
                    {
                        main_file = Some(candidate);
                    }
                }
                if let Some(p) = proj.preview.filter(|s| !s.trim().is_empty()) {
                    let candidate = folder.join(&p);
                    if candidate.is_file()
                        && candidate
                            .canonicalize()
                            .ok()
                            .zip(folder.canonicalize().ok())
                            .is_some_and(|(f, r)| f.starts_with(r))
                    {
                        preview_file = Some(candidate);
                    }
                }
                if let Some(d) = proj.description {
                    description = d.trim().to_string();
                }
                if let Some(tg) = proj.tags {
                    tags = tg;
                }
                if let Some(wid) = proj.workshopid {
                    let s = match wid {
                        serde_json::Value::String(v) => v,
                        serde_json::Value::Number(n) => n.to_string(),
                        _ => String::new(),
                    };
                    if !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit()) {
                        item_id = s;
                    }
                }
            }
        }
    }

    // Ignore arbitrary folders that have neither project.json nor numeric Workshop ID nor media preview
    if !project_path.is_file() && item_id.is_empty() {
        return None;
    }

    if preview_file.is_none() {
        for cand in [
            "preview.jpg",
            "preview.jpeg",
            "preview.png",
            "preview.gif",
            "preview.bmp",
        ] {
            let p = folder.join(cand);
            if p.is_file() {
                preview_file = Some(p);
                break;
            }
        }
    }

    if main_file.is_none() {
        if let Ok(rd) = std::fs::read_dir(folder) {
            for entry in rd.flatten() {
                let p = entry.path();
                if let Some(ext) = p.extension().and_then(|e| e.to_str()) {
                    let ext_l = ext.to_ascii_lowercase();
                    if matches!(
                        ext_l.as_str(),
                        "mp4" | "webm" | "mkv" | "mov" | "html" | "pkg"
                    ) {
                        main_file = Some(p);
                        if wallpaper_type.is_empty() {
                            wallpaper_type = match ext_l.as_str() {
                                "mp4" | "webm" | "mkv" | "mov" => "video".into(),
                                "html" => "web".into(),
                                "pkg" => "scene".into(),
                                _ => String::new(),
                            };
                        }
                        break;
                    }
                }
            }
        }
    }

    // Ignore orphan SteamCMD cache folders that only hold leftover metadata with no media file
    if is_from_cache && main_file.is_none() {
        return None;
    }

    if wallpaper_type.is_empty() {
        wallpaper_type = "workshop".to_string();
    }

    let size_bytes = dir_size_bytes(folder);

    Some(WallpaperEntry {
        folder: folder.to_path_buf(),
        item_id,
        title,
        wallpaper_type,
        main_file,
        preview_file,
        description,
        tags,
        size_bytes,
        is_from_cache,
    })
}

fn extract_id_from_folder_name(name: &str) -> Option<String> {
    if name.len() >= 5 && name.len() <= 16 && name.bytes().all(|b| b.is_ascii_digit()) {
        return Some(name.to_string());
    }
    if let (Some(open), Some(close)) = (name.rfind('('), name.rfind(')')) {
        if close > open {
            let inner = name[open + 1..close].trim();
            if inner.len() >= 5 && inner.len() <= 16 && inner.bytes().all(|b| b.is_ascii_digit()) {
                return Some(inner.to_string());
            }
        }
    }
    None
}

pub fn dir_size_bytes(path: &Path) -> u64 {
    let mut total = 0u64;
    let Ok(rd) = std::fs::read_dir(path) else {
        return 0;
    };
    for entry in rd.flatten() {
        let p = entry.path();
        if let Ok(meta) = entry.metadata() {
            if meta.is_file() {
                total = total.saturating_add(meta.len());
            } else if meta.is_dir() {
                total = total.saturating_add(dir_size_bytes(&p));
            }
        }
    }
    total
}

pub fn copy_dir_recursive(src: &Path, dst: &Path) -> Result<u64, String> {
    std::fs::create_dir_all(dst)
        .map_err(|e| format!("Failed to create folder '{}': {e}", dst.display()))?;
    let mut copied = 0u64;
    let rd = std::fs::read_dir(src)
        .map_err(|e| format!("Failed to read folder '{}': {e}", src.display()))?;
    for entry in rd.flatten() {
        let from = entry.path();
        let to = dst.join(entry.file_name());
        let ft = entry
            .file_type()
            .map_err(|e| format!("Failed to inspect '{}': {e}", from.display()))?;
        if ft.is_dir() {
            copied += copy_dir_recursive(&from, &to)?;
        } else if ft.is_file() {
            let bytes = std::fs::copy(&from, &to)
                .map_err(|e| format!("Failed to copy '{}': {e}", from.display()))?;
            copied += bytes;
        }
    }
    Ok(copied)
}

pub fn read_project_workshop_id(folder: &Path) -> Option<String> {
    let raw = std::fs::read_to_string(folder.join("project.json")).ok()?;
    let trimmed = raw.strip_prefix('\u{feff}').unwrap_or(&raw);
    let proj = serde_json::from_str::<ProjectJson>(trimmed).ok()?;
    let wid = proj.workshopid?;
    let s = match wid {
        serde_json::Value::String(v) => v,
        serde_json::Value::Number(n) => n.to_string(),
        _ => return None,
    };
    if !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit()) {
        Some(s)
    } else {
        None
    }
}

pub fn find_existing_item_folder(root: &Path, item_id: &str) -> Option<PathBuf> {
    let direct = root.join(item_id);
    if direct.is_dir() {
        return Some(direct);
    }
    let suffix = format!("({item_id})");
    if let Ok(rd) = std::fs::read_dir(root) {
        for entry in rd.flatten() {
            let p = entry.path();
            if p.is_dir() {
                let name = entry.file_name().to_string_lossy().to_string();
                if name.ends_with(&suffix) {
                    return Some(p);
                }
                if read_project_workshop_id(&p).as_deref() == Some(item_id) {
                    return Some(p);
                }
            }
        }
    }
    None
}
