use serde::Deserialize;
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone)]
pub struct WallpaperEntry {
    pub folder: PathBuf,
    pub loose: bool,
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
    let mut todo = vec![root.to_path_buf()];
    while let Some(dir) = todo.pop() {
        let Ok(rd) = std::fs::read_dir(&dir) else {
            continue;
        };
        for item in rd.flatten() {
            let path = item.path();
            let Ok(meta) = item.metadata() else { continue };
            use std::os::windows::fs::MetadataExt;
            if meta.file_attributes() & 0x400 != 0
                || item.file_name().to_string_lossy().starts_with('.')
            {
                continue;
            }
            if meta.is_dir() {
                if is_from_cache
                    || path.join("project.json").is_file()
                    || path.join(".luma-id").is_file()
                {
                    if let Some(entry) = inspect_wallpaper_folder(&path, is_from_cache) {
                        entries.push(entry);
                    }
                } else {
                    todo.push(path);
                }
            } else if !is_from_cache && meta.is_file() {
                let Some(kind) = kind(&path) else { continue };
                let title = path
                    .file_stem()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .into_owned();
                let preview_file = if kind == "gif" || kind == "image" {
                    Some(path.clone())
                } else {
                    None
                };
                entries.push(WallpaperEntry {
                    folder: dir.clone(),
                    loose: true,
                    item_id: String::new(),
                    title,
                    wallpaper_type: kind.into(),
                    main_file: Some(path),
                    preview_file,
                    description: "Local file".into(),
                    tags: vec![],
                    size_bytes: meta.len(),
                    is_from_cache: false,
                });
            }
        }
    }
    entries.sort_by_cached_key(|e| (std::cmp::Reverse(e.modified_key()), e.key().to_path_buf()));
    entries
}

fn kind(path: &Path) -> Option<&'static str> {
    match path.extension()?.to_str()?.to_ascii_lowercase().as_str() {
        "mp4" | "m4v" | "mov" | "webm" | "avi" | "mkv" | "wmv" | "flv" | "mpg" | "mpeg" | "ts"
        | "m2ts" | "ogv" => Some("video"),
        "gif" => Some("gif"),
        "jpg" | "jpeg" | "bmp" | "png" | "webp" => Some("image"),
        "html" | "htm" => Some("web"),
        "pkg" => Some("scene"),
        "json"
            if path
                .file_name()?
                .to_str()?
                .eq_ignore_ascii_case("scene.json") =>
        {
            Some("scene")
        }
        _ => None,
    }
}
impl WallpaperEntry {
    pub fn key(&self) -> &Path {
        if self.loose {
            self.main_file.as_deref().unwrap_or(&self.folder)
        } else {
            &self.folder
        }
    }
    pub fn delete(&self) -> std::io::Result<()> {
        use std::os::windows::fs::MetadataExt;
        if self.loose {
            let target = self.main_file.as_deref().ok_or_else(|| {
                std::io::Error::new(std::io::ErrorKind::NotFound, "Missing loose media path")
            })?;
            let meta = std::fs::symlink_metadata(target)?;
            if meta.file_attributes() & 0x400 != 0 || !meta.is_file() {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::PermissionDenied,
                    "Refusing to delete non-regular file or link",
                ));
            }
            std::fs::remove_file(target)
        } else {
            let meta = std::fs::symlink_metadata(&self.folder)?;
            if meta.file_attributes() & 0x400 != 0 || !meta.is_dir() {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::PermissionDenied,
                    "Refusing to delete non-directory or link",
                ));
            }
            std::fs::remove_dir_all(&self.folder)
        }
    }
    pub fn artwork(&self) -> Option<&PathBuf> {
        self.preview_file.as_ref().or_else(|| {
            self.main_file
                .as_ref()
                .filter(|p| matches!(kind(p), Some("image" | "gif" | "video")))
        })
    }
    pub fn playable(&self) -> bool {
        !self.wallpaper_type.eq_ignore_ascii_case("application")
            && self.main_file.as_deref().and_then(kind).is_some()
    }
    pub fn matches_item(&self, id: &str, title: &str, bytes: u64) -> bool {
        !self.loose
            && !self.is_from_cache
            && if self.item_id.is_empty() {
                bytes > 0 && self.size_bytes == bytes && self.title == title
            } else {
                self.item_id == id
            }
    }
    fn modified_key(&self) -> u64 {
        std::fs::metadata(self.key())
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
        .map(|id| id.trim().to_string())
        .filter(|id| !id.is_empty() && id.bytes().all(|b| b.is_ascii_digit()))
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
                        serde_json::Value::String(v) => v.trim().to_string(),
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
        let folder_canon = folder.canonicalize().ok();
        for cand in [
            "preview.jpg",
            "preview.jpeg",
            "preview.png",
            "preview.gif",
            "preview.bmp",
            "preview.webp",
        ] {
            let p = folder.join(cand);
            if p.is_file()
                && p.canonicalize()
                    .ok()
                    .zip(folder_canon.as_ref())
                    .is_some_and(|(f, r)| f.starts_with(r))
            {
                preview_file = Some(p);
                break;
            }
        }
    }

    if main_file.is_none() {
        let mut files: Vec<_> = std::fs::read_dir(folder)
            .ok()?
            .flatten()
            .map(|e| e.path())
            .filter(|p| {
                p.is_file()
                    && Some(p) != preview_file.as_ref()
                    && kind(p).is_some()
                    && p.canonicalize()
                        .ok()
                        .zip(folder.canonicalize().ok())
                        .is_some_and(|(file, root)| file.starts_with(root))
            })
            .collect();
        files.sort();
        let ty = wallpaper_type.to_ascii_lowercase();
        main_file = files.into_iter().find(|p| match kind(p) {
            Some(t) if ty.is_empty() || ty == t => true,
            Some("gif" | "image") => ty == "video",
            _ => false,
        });
    }
    if wallpaper_type.is_empty() {
        if let Some(t) = main_file.as_deref().and_then(kind) {
            wallpaper_type = t.into();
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
        loose: false,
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
            use std::os::windows::fs::MetadataExt;
            if meta.file_attributes() & 0x400 != 0 {
                continue;
            }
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
        serde_json::Value::String(v) => v.trim().to_string(),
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

/// Lightweight multi-selection state for the Library list (indices into `library`).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LibSelection {
    selected: BTreeSet<usize>,
    anchor: Option<usize>,
}

impl LibSelection {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn is_selected(&self, idx: usize) -> bool {
        self.selected.contains(&idx)
    }

    pub fn len(&self) -> usize {
        self.selected.len()
    }

    pub fn is_empty(&self) -> bool {
        self.selected.is_empty()
    }

    pub fn is_all_selected(&self, total: usize) -> bool {
        total > 0 && self.selected.len() == total
    }

    pub fn indices(&self) -> Vec<usize> {
        self.selected.iter().copied().collect()
    }

    pub fn set_anchor(&mut self, idx: usize, len: usize) {
        if idx < len {
            self.anchor = Some(idx);
        }
    }

    /// Toggles `idx` in or out of the selection, updating the range anchor.
    /// Returns `true` if `idx` is selected after the toggle.
    pub fn toggle(&mut self, idx: usize, len: usize) -> bool {
        if idx >= len {
            return false;
        }
        self.anchor = Some(idx);
        if self.selected.remove(&idx) {
            false
        } else {
            self.selected.insert(idx);
            true
        }
    }

    /// Selects a contiguous range between the current anchor (or `fallback_anchor`) and `target`.
    /// When `additive` is false, replaces any existing selection with the range.
    pub fn select_range(
        &mut self,
        target: usize,
        len: usize,
        fallback_anchor: Option<usize>,
        additive: bool,
    ) {
        if target >= len {
            return;
        }
        let start = self
            .anchor
            .or(fallback_anchor)
            .filter(|&a| a < len)
            .unwrap_or(target);
        if !additive {
            self.selected.clear();
        }
        let lo = start.min(target);
        let hi = start.max(target);
        for i in lo..=hi {
            self.selected.insert(i);
        }
        if self.anchor.is_none() {
            self.anchor = Some(start);
        }
    }

    pub fn select_all(&mut self, len: usize) {
        self.selected.clear();
        for i in 0..len {
            self.selected.insert(i);
        }
        if len > 0 && self.anchor.is_none() {
            self.anchor = Some(0);
        } else if len == 0 {
            self.anchor = None;
        }
    }

    pub fn clear(&mut self) {
        self.selected.clear();
        self.anchor = None;
    }

    /// Remaps selected indices after `refresh_library` so surviving wallpapers stay selected
    /// even if items were added, removed, or reordered.
    pub fn retain_by_paths(&mut self, old_paths: &[PathBuf], new_paths: &[PathBuf]) {
        if self.selected.is_empty() && self.anchor.is_none() {
            return;
        }
        let prev_selected: Vec<&PathBuf> = self
            .selected
            .iter()
            .filter_map(|&i| old_paths.get(i))
            .collect();
        let prev_anchor = self.anchor.and_then(|i| old_paths.get(i));

        self.selected.clear();
        self.anchor = None;

        for (new_idx, p) in new_paths.iter().enumerate() {
            if prev_selected.iter().any(|old| *old == p) {
                self.selected.insert(new_idx);
            }
            if prev_anchor.is_some_and(|old| old == p) {
                self.anchor = Some(new_idx);
            }
        }
    }

    pub fn total_selected_bytes(&self, entries: &[WallpaperEntry]) -> u64 {
        self.selected
            .iter()
            .filter_map(|&i| entries.get(i))
            .fold(0u64, |acc, e| acc.saturating_add(e.size_bytes))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn toggle_and_clear() {
        let mut sel = LibSelection::new();
        assert!(sel.is_empty());
        assert!(sel.toggle(1, 4));
        assert!(sel.toggle(3, 4));
        assert_eq!(sel.indices(), vec![1, 3]);
        assert_eq!(sel.len(), 2);
        assert!(!sel.toggle(1, 4));
        assert_eq!(sel.indices(), vec![3]);
        sel.clear();
        assert!(sel.is_empty());
        assert_eq!(sel.anchor, None);
    }

    #[test]
    fn shift_range_select_forward_backward_and_additive() {
        let mut sel = LibSelection::new();
        sel.set_anchor(1, 6);
        sel.select_range(4, 6, None, false);
        assert_eq!(sel.indices(), vec![1, 2, 3, 4]);
        // Extending backwards from the same anchor replaces the previous range
        sel.select_range(0, 6, None, false);
        assert_eq!(sel.indices(), vec![0, 1]);
        // Additive range (Ctrl+Shift+Click) keeps existing selection
        sel.select_range(3, 6, None, true);
        assert_eq!(sel.indices(), vec![0, 1, 2, 3]);
    }

    #[test]
    fn range_uses_fallback_anchor_when_no_anchor_set() {
        let mut sel = LibSelection::new();
        sel.select_range(4, 6, Some(2), false);
        assert_eq!(sel.indices(), vec![2, 3, 4]);
        assert_eq!(sel.anchor, Some(2));
    }

    #[test]
    fn select_all_and_is_all_selected() {
        let mut sel = LibSelection::new();
        assert!(!sel.is_all_selected(0));
        sel.select_all(3);
        assert!(sel.is_all_selected(3));
        assert_eq!(sel.indices(), vec![0, 1, 2]);
        sel.toggle(1, 3);
        assert!(!sel.is_all_selected(3));
        sel.select_all(0);
        assert!(sel.is_empty());
    }

    #[test]
    fn retain_by_paths_after_deletion_and_reorder() {
        let old = vec![
            PathBuf::from("a"),
            PathBuf::from("b"),
            PathBuf::from("c"),
            PathBuf::from("d"),
        ];
        let mut sel = LibSelection::new();
        sel.toggle(1, 4); // b
        sel.toggle(3, 4); // d (anchor)

        // Delete "b" and reorder "d" to index 0
        let new = vec![PathBuf::from("d"), PathBuf::from("a"), PathBuf::from("c")];
        sel.retain_by_paths(&old, &new);
        assert_eq!(sel.indices(), vec![0]);
        assert_eq!(sel.anchor, Some(0));
    }

    #[test]
    fn out_of_bounds_indices_ignored() {
        let mut sel = LibSelection::new();
        assert!(!sel.toggle(5, 3));
        sel.select_range(5, 3, Some(0), false);
        assert!(sel.is_empty());
    }
}

#[test]
fn external_entries_are_independent_and_projects_are_not_duplicated() {
    use std::fs;
    let root = std::env::temp_dir().join(format!(
        "luma-external-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    fs::create_dir_all(root.join("123/album")).unwrap();
    fs::create_dir_all(root.join("project")).unwrap();
    fs::create_dir_all(root.join("site")).unwrap();
    for name in [
        "a.GIF",
        "b.WEBM",
        "c.png",
        "123/album/d.MP4",
        "project/scene.pkg",
        "project/preview.gif",
        "site/index.html",
        "ignored.exe",
    ] {
        fs::write(root.join(name), b"fixture").unwrap();
    }
    fs::write(
        root.join("project/project.json"),
        r#"{"type":"scene","file":"scene.json"}"#,
    )
    .unwrap();
    fs::write(
        root.join("site/project.json"),
        r#"{"type":"web","file":"index.html"}"#,
    )
    .unwrap();
    let list = scan_directory(&root, false);
    assert_eq!(list.len(), 6);
    assert!(list.iter().all(WallpaperEntry::playable));
    let keys: BTreeSet<_> = list.iter().map(WallpaperEntry::key).collect();
    assert_eq!(keys.len(), 6);
    list.iter()
        .find(|e| e.title == "a")
        .unwrap()
        .delete()
        .unwrap();
    assert!(root.join("b.WEBM").is_file() && root.join("project/preview.gif").is_file());
    assert_eq!(scan_directory(&root, false).len(), 5);
    // Only remove this test's private fixture tree.
    assert!(
        root.starts_with(std::env::temp_dir())
            && root
                .file_name()
                .unwrap()
                .to_string_lossy()
                .starts_with("luma-external-")
    );
    fs::remove_dir_all(root).unwrap();
}

#[cfg(test)]
mod external_and_safety_tests {
    use super::*;
    use std::fs;

    fn unique_scratch_dir(label: &str) -> PathBuf {
        let base = std::env::var_os("LUMA_TEST_ROOT")
            .map(PathBuf::from)
            .unwrap_or_else(std::env::temp_dir);
        let dir = base.join(format!(
            "luma-{label}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn external_formats_unicode_nested_and_accurate_sizes() {
        let root = unique_scratch_dir("formats");
        fs::create_dir_all(root.join("Azure")).unwrap();
        fs::create_dir_all(root.join("日本語フォルダ/sub")).unwrap();
        fs::create_dir_all(root.join("ws_project/nested")).unwrap();
        fs::create_dir_all(root.join("webp_proj")).unwrap();

        let files: &[(&str, &[u8])] = &[
            ("Azure/Azure-Knight.gif", &[1u8; 100]),
            ("Azure/Neighbor.mp4", &[2u8; 250]),
            ("clip.mkv", &[3u8; 30]),
            ("clip2.mov", &[4u8; 40]),
            ("clip3.avi", &[5u8; 50]),
            ("clip4.m4v", &[6u8; 60]),
            ("日本語フォルダ/sub/ロキシー.webp", &[7u8; 70]),
            ("ws_project/video.mp4", &[8u8; 500]),
            ("ws_project/nested/extra.gif", &[9u8; 200]),
            ("ws_project/preview.png", &[10u8; 50]),
            ("webp_proj/scene.pkg", &[11u8; 300]),
            ("webp_proj/preview.webp", &[12u8; 80]),
            ("readme.txt", b"ignored"),
        ];
        for (rel, data) in files {
            fs::write(root.join(rel), data).unwrap();
        }
        let ws_pj = br#"{"title":"WS","type":"video","file":"video.mp4","workshopid":" 12345678 "}"#;
        fs::write(root.join("ws_project/project.json"), ws_pj).unwrap();
        let webp_pj = br#"{"title":"SceneWithWebp","type":"scene","file":"scene.pkg"}"#;
        fs::write(root.join("webp_proj/project.json"), webp_pj).unwrap();

        let entries = scan_directory(&root, false);
        assert_eq!(entries.len(), 9, "nested project media must not duplicate");

        let azure = entries.iter().find(|e| e.title == "Azure-Knight").unwrap();
        assert!(azure.loose);
        assert_eq!(azure.size_bytes, 100);
        assert_eq!(azure.wallpaper_type, "gif");

        let roxy = entries.iter().find(|e| e.title == "ロキシー").unwrap();
        assert!(roxy.loose);
        assert_eq!(roxy.size_bytes, 70);
        assert_eq!(roxy.wallpaper_type, "image");

        let ws = entries.iter().find(|e| e.title == "WS").unwrap();
        assert!(!ws.loose);
        assert_eq!(ws.item_id, "12345678");
        assert_eq!(ws.size_bytes, 500 + 200 + 50 + ws_pj.len() as u64);

        let webp_scene = entries
            .iter()
            .find(|e| e.title == "SceneWithWebp")
            .unwrap();
        assert_eq!(webp_scene.wallpaper_type, "scene");
        assert_eq!(
            webp_scene.preview_file.as_deref(),
            Some(root.join("webp_proj/preview.webp").as_path())
        );

        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn single_and_bulk_delete_never_remove_neighbors() {
        let root = unique_scratch_dir("delete-safety");
        fs::create_dir_all(root.join("Azure")).unwrap();
        fs::create_dir_all(root.join("Solo")).unwrap();
        fs::create_dir_all(root.join("Project (55555)")).unwrap();
        fs::write(root.join("Azure/Azure-Knight.gif"), b"knight").unwrap();
        fs::write(root.join("Azure/KeepMe.mp4"), b"neighbor").unwrap();
        fs::write(root.join("Solo/only.gif"), b"solo").unwrap();
        fs::write(root.join("Project (55555)/video.mp4"), b"vid").unwrap();
        fs::write(root.join("Project (55555)/project.json"), b"{}").unwrap();
        fs::write(root.join("Project (55555)/.luma-id"), b"55555\r\n").unwrap();

        let entries = scan_directory(&root, false);
        assert_eq!(entries.len(), 4);
        let proj = entries.iter().find(|e| e.folder.ends_with("Project (55555)")).unwrap();
        assert_eq!(proj.item_id, "55555");

        // Single delete of one loose file in a multi-file subfolder leaves neighbor untouched.
        entries
            .iter()
            .find(|e| e.title == "Azure-Knight")
            .unwrap()
            .delete()
            .unwrap();
        assert!(!root.join("Azure/Azure-Knight.gif").exists());
        assert!(root.join("Azure/KeepMe.mp4").is_file());

        // Bulk delete of a loose solo file + a project folder still leaves Azure/KeepMe.mp4 intact.
        for e in entries
            .iter()
            .filter(|e| e.title == "only" || e.item_id == "55555")
        {
            e.delete().unwrap();
        }
        assert!(!root.join("Solo/only.gif").exists());
        assert!(root.join("Solo").is_dir());
        assert!(!root.join("Project (55555)").exists());
        assert!(root.join("Azure/KeepMe.mp4").is_file());

        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn empty_luma_id_falls_back_to_folder_name_and_scene_web_flags() {
        let root = unique_scratch_dir("luma-id");
        let dir = root.join("Cool (987654321)");
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join(".luma-id"), b"  \r\n").unwrap();
        fs::write(dir.join("scene.pkg"), b"pkg").unwrap();
        fs::write(
            dir.join("project.json"),
            br#"{"title":"Cool","type":"scene","file":"scene.pkg"}"#,
        )
        .unwrap();
        let entry = inspect_wallpaper_folder(&dir, false).unwrap();
        assert_eq!(entry.item_id, "987654321");
        assert!(entry.playable());
        assert_eq!(entry.wallpaper_type, "scene");

        let app_dir = root.join("App (123456)");
        fs::create_dir_all(&app_dir).unwrap();
        fs::write(app_dir.join("app.html"), b"<html></html>").unwrap();
        fs::write(
            app_dir.join("project.json"),
            br#"{"title":"MyApp","type":"application","file":"app.html"}"#,
        )
        .unwrap();
        let app_entry = inspect_wallpaper_folder(&app_dir, false).unwrap();
        assert!(!app_entry.playable());
        assert_eq!(app_entry.wallpaper_type, "application");

        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn real_wallpapers_readonly_check() {
        let Some(path) = std::env::var_os("LUMA_REAL_WALLPAPERS") else {
            return;
        };
        let entries = scan_directory(Path::new(&path), false);
        let titles: Vec<String> = entries.iter().map(|e| e.title.clone()).collect();
        eprintln!("REAL_SCAN({}): {:?}", entries.len(), titles);
        for e in &entries {
            eprintln!(
                "  loose={} id={:?} type={} playable={} size={} key={} preview={:?}",
                e.loose,
                e.item_id,
                e.wallpaper_type,
                e.playable(),
                e.size_bytes,
                e.key().display(),
                e.preview_file.as_deref()
            );
        }
        assert_eq!(entries.len(), 5, "expected 5 unique entries: {titles:?}");
        let keys: BTreeSet<_> = entries.iter().map(WallpaperEntry::key).collect();
        assert_eq!(keys.len(), 5);
        for needle in [
            "Azure-Knight",
            "Burnout",
            "Cozy Campfire",
            "Post Apocalyptic Nature Scene",
            "Roxy Migurdia",
        ] {
            assert!(
                entries.iter().any(|e| e.title.contains(needle)),
                "missing {needle} in {titles:?}"
            );
        }
    }
}
