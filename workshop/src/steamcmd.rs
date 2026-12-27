use std::io::{BufReader, Read};
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use crate::config::{app_data_dir, FolderNaming};
use crate::library::{copy_dir_recursive, dir_size_bytes, read_project_workshop_id};
use crate::parser::{sanitize_exact_title, sanitize_folder_name};
use crate::steam_api::download_file_with_progress;

const CREATE_NO_WINDOW: u32 = 0x0800_0000;
const STEAMCMD_ZIP_URL: &str = "https://steamcdn-a.akamaihd.net/client/installer/steamcmd.zip";

#[derive(Debug, Clone)]
pub struct DownloadOutcome {
    pub item_id: String,
    pub saved_dir: PathBuf,
    pub total_bytes: u64,
}

#[derive(Debug, Clone)]
pub enum DownloadError {
    Cancelled,
    NeedsAuth(String),
    Failed(String),
}

#[derive(Debug, Clone)]
pub struct DownloadRequest {
    pub steamcmd_exe: PathBuf,
    pub app_id: String,
    pub item_id: String,
    pub title: String,
    pub expected_bytes: u64,
    pub dest_root: PathBuf,
    pub naming: FolderNaming,
    pub keep_cache: bool,
    pub steam_username: Option<String>,
}

pub fn default_install_dir() -> PathBuf {
    app_data_dir().join("steamcmd")
}

pub fn steamcmd_root(steamcmd_exe: &Path) -> PathBuf {
    steamcmd_exe
        .parent()
        .map(|p| p.to_path_buf())
        .unwrap_or_else(default_install_dir)
}

pub fn workshop_content_dir(steamcmd_exe: &Path, app_id: &str) -> PathBuf {
    steamcmd_root(steamcmd_exe)
        .join("steamapps")
        .join("workshop")
        .join("content")
        .join(app_id)
}

pub fn workshop_downloading_dir(steamcmd_exe: &Path, app_id: &str) -> PathBuf {
    steamcmd_root(steamcmd_exe)
        .join("steamapps")
        .join("workshop")
        .join("downloading")
        .join(app_id)
}

pub fn content_log_path(steamcmd_exe: &Path) -> PathBuf {
    steamcmd_root(steamcmd_exe)
        .join("logs")
        .join("content_log.txt")
}

/// Reads ONLY the cached Steam account name(s) from `<steamcmd>/config/config.vdf`.
/// Never reads or exposes passwords, tokens, or decryption keys.
pub fn detect_cached_steam_account(steamcmd_exe: &Path) -> Option<String> {
    let vdf_path = steamcmd_root(steamcmd_exe)
        .join("config")
        .join("config.vdf");
    let raw = std::fs::read_to_string(vdf_path).ok()?;
    parse_cached_account_from_vdf(&raw)
}

fn parse_cached_account_from_vdf(raw: &str) -> Option<String> {
    let mut in_accounts = false;
    let mut saw_accounts_header = false;
    let mut depth = 0i32;

    for line in raw.lines() {
        let trimmed = line.trim();
        if !in_accounts {
            if !saw_accounts_header {
                if trimmed.eq_ignore_ascii_case("\"Accounts\"") {
                    saw_accounts_header = true;
                }
            } else if trimmed == "{" {
                in_accounts = true;
                depth = 1;
            } else if !trimmed.is_empty() {
                saw_accounts_header = false;
            }
            continue;
        }

        if trimmed == "{" {
            depth += 1;
            continue;
        }
        if trimmed == "}" {
            depth -= 1;
            if depth <= 0 {
                break;
            }
            continue;
        }
        // Account names sit as single quoted tokens directly inside "Accounts" { ... }
        if depth == 1 && trimmed.starts_with('"') && trimmed.ends_with('"') && trimmed.len() >= 3 {
            let name = &trimmed[1..trimmed.len() - 1];
            if !name.is_empty() && !name.contains('"') {
                return Some(name.to_string());
            }
        }
    }
    None
}

// Only edit Valve's two saved-login sections. Preserve the rest of the local
// SteamCMD store byte for byte, including line endings and unrelated settings.
fn signed_out_config(raw: &str) -> std::io::Result<String> {
    let mut result = String::with_capacity(raw.len());
    let mut lines = raw.split_inclusive('\n');
    while let Some(line) = lines.next() {
        let key = line.trim();
        if !key.eq_ignore_ascii_case("\"Accounts\"")
            && !key.eq_ignore_ascii_case("\"ConnectCache\"")
        {
            result.push_str(line);
            continue;
        }
        if lines.next().map(str::trim) != Some("{") {
            return Err(std::io::ErrorKind::InvalidData.into());
        }
        let mut depth = 1;
        for part in lines.by_ref() {
            match part.trim() {
                "{" => depth += 1,
                "}" => depth -= 1,
                _ => {}
            }
            if depth == 0 {
                break;
            }
        }
        if depth != 0 {
            return Err(std::io::ErrorKind::InvalidData.into());
        }
    }
    Ok(result)
}

pub fn sign_out() -> std::io::Result<()> {
    forget_login(&default_install_dir())
}

fn forget_login(root: &Path) -> std::io::Result<()> {
    use std::{
        fs,
        io::{ErrorKind, Write},
        os::windows::fs::MetadataExt,
    };
    let dir = root.join("config");
    let path = dir.join("config.vdf");
    for part in [root, dir.as_path(), path.as_path()] {
        match fs::symlink_metadata(part) {
            Ok(meta) if meta.file_attributes() & 0x400 != 0 => {
                return Err(ErrorKind::PermissionDenied.into())
            }
            Ok(_) => {}
            Err(e) if e.kind() == ErrorKind::NotFound => return Ok(()),
            Err(e) => return Err(e),
        }
    }
    let raw = fs::read_to_string(&path)?;
    let cleaned = signed_out_config(&raw)?;
    if raw == cleaned {
        return Err(ErrorKind::InvalidData.into());
    }
    // A failed write must leave the old session and settings intact.
    let temp = dir.join(format!(".luma-signout-{}.tmp", std::process::id()));
    let mut file = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&temp)?;
    let saved = file
        .write_all(cleaned.as_bytes())
        .and_then(|_| file.sync_all());
    drop(file);
    let result = saved.and_then(|_| fs::rename(&temp, &path));
    if result.is_err() {
        let _ = fs::remove_file(&temp);
    }
    result
}

#[cfg(test)]
mod logout_tests {
    use super::*;
    #[test]
    fn clears_all_accounts_and_saved_sessions_only() {
        let input="\"Steam\"\r\n{\r\n\"ConnectCache\"\r\n{\r\n\"sample\" \"placeholder\"\r\n}\r\n\"Accounts\"\r\n{\r\n\"sample\"\r\n{\r\n}\r\n\"other\"\r\n{\r\n}\r\n}\r\n\"Language\" \"english\"\r\n}\r\n";
        assert_eq!(
            parse_cached_account_from_vdf(input).as_deref(),
            Some("sample")
        );
        let output = signed_out_config(input).unwrap();
        assert_eq!(
            output,
            "\"Steam\"\r\n{\r\n\"Language\" \"english\"\r\n}\r\n"
        );
        assert!(parse_cached_account_from_vdf(&output).is_none());
    }
    #[test]
    fn refuses_unfinished_sections() {
        assert!(signed_out_config("\"Accounts\"\n{\n\"sample\"\n{\n}\n").is_err());
        assert!(signed_out_config("\"ConnectCache\"\n\"unexpected\"").is_err());
    }
    #[test]
    fn preserves_unrelated_values() {
        let s = "\"Label\" \"Accounts\"\n\"Other\"\n{\n}\n";
        assert_eq!(signed_out_config(s).unwrap(), s);
    }
}

fn file_len_or_zero(path: &Path) -> u64 {
    std::fs::metadata(path).map(|m| m.len()).unwrap_or(0)
}

fn read_tail_since(path: &Path, offset: u64) -> String {
    use std::io::{Seek, SeekFrom};
    let Ok(mut file) = std::fs::File::open(path) else {
        return String::new();
    };
    let Ok(len) = file.metadata().map(|m| m.len()) else {
        return String::new();
    };
    let start = if offset <= len { offset } else { 0 };
    if file.seek(SeekFrom::Start(start)).is_err() {
        return String::new();
    }
    let mut buf = Vec::new();
    let _ = file.read_to_end(&mut buf);
    String::from_utf8_lossy(&buf).replace('\0', "")
}

pub fn detect_steamcmd(_: Option<&str>) -> Option<PathBuf> {
    let exe = default_install_dir().join("steamcmd.exe");
    exe.is_file().then_some(exe)
}

pub fn install_steamcmd<FLog, FProg>(
    dest_dir: &Path,
    cancel: &AtomicBool,
    mut on_log: FLog,
    mut on_progress: FProg,
) -> Result<PathBuf, String>
where
    FLog: FnMut(String),
    FProg: FnMut(u64, u64, String),
{
    std::fs::create_dir_all(dest_dir)
        .map_err(|e| format!("Could not create SteamCMD directory: {e}"))?;
    let zip_path = dest_dir.join("steamcmd.zip");
    on_log(format!("Downloading SteamCMD from {STEAMCMD_ZIP_URL}..."));
    on_progress(0, 0, "Downloading official SteamCMD...".into());

    download_file_with_progress(STEAMCMD_ZIP_URL, &zip_path, cancel, |done, total| {
        on_progress(done, total, "Downloading official SteamCMD...".into());
    })?;

    if cancel.load(Ordering::Relaxed) {
        let _ = std::fs::remove_file(&zip_path);
        return Err("Cancelled".into());
    }

    on_log("Extracting steamcmd.zip...".into());
    on_progress(1, 1, "Extracting SteamCMD...".into());

    let tar_status = Command::new("tar.exe")
        .args([
            "-xf",
            &zip_path.to_string_lossy(),
            "-C",
            &dest_dir.to_string_lossy(),
        ])
        .creation_flags(CREATE_NO_WINDOW)
        .status();

    let extracted_ok = matches!(tar_status, Ok(s) if s.success());
    if !extracted_ok {
        on_log("tar.exe unavailable; falling back to PowerShell Expand-Archive...".into());
        let ps_cmd = format!(
            "Expand-Archive -LiteralPath '{}' -DestinationPath '{}' -Force",
            zip_path.to_string_lossy().replace('\'', "''"),
            dest_dir.to_string_lossy().replace('\'', "''"),
        );
        let ps_status = Command::new("powershell.exe")
            .args(["-NoProfile", "-Command", &ps_cmd])
            .creation_flags(CREATE_NO_WINDOW)
            .status()
            .map_err(|e| format!("Failed to extract steamcmd.zip: {e}"))?;
        if !ps_status.success() {
            let _ = std::fs::remove_file(&zip_path);
            return Err("Failed to extract steamcmd.zip".into());
        }
    }

    let _ = std::fs::remove_file(&zip_path);
    let exe = dest_dir.join("steamcmd.exe");
    if !exe.is_file() {
        return Err("Extraction succeeded, but steamcmd.exe was not found.".into());
    }
    on_log(format!("SteamCMD installed to {}", exe.display()));
    Ok(exe)
}

pub fn target_folder_name(naming: FolderNaming, title: &str, item_id: &str) -> String {
    match naming {
        FolderNaming::TitleOnly => sanitize_exact_title(title, item_id),
        FolderNaming::TitleAndId => sanitize_folder_name(title, item_id),
        FolderNaming::IdOnly => item_id.to_string(),
    }
}

/// Resolves the output folder path, appending `(<item_id>)` only if a different
/// wallpaper already occupies the exact same folder name.
pub fn resolve_destination_dir(
    dest_root: &Path,
    naming: FolderNaming,
    title: &str,
    item_id: &str,
) -> PathBuf {
    let base_name = target_folder_name(naming, title, item_id);
    let candidate = dest_root.join(&base_name);
    if naming == FolderNaming::TitleOnly
        && candidate.exists()
        && read_project_workshop_id(&candidate).is_none()
    {
        return dest_root.join(sanitize_folder_name(title, item_id));
    }
    if naming == FolderNaming::TitleOnly && candidate.exists() {
        if let Some(existing_id) = read_project_workshop_id(&candidate) {
            if existing_id != item_id {
                return dest_root.join(sanitize_folder_name(title, item_id));
            }
        }
    }
    candidate
}

fn force_remove_dir_all(path: &Path) {
    if !path.exists() {
        return;
    }
    if std::fs::remove_dir_all(path).is_ok() {
        return;
    }
    // Clear read-only flags recursively and retry once
    if let Ok(rd) = std::fs::read_dir(path) {
        for entry in rd.flatten() {
            let p = entry.path();
            if p.is_dir() {
                force_remove_dir_all(&p);
            } else if let Ok(meta) = p.metadata() {
                let mut perms = meta.permissions();
                if perms.readonly() {
                    perms.set_readonly(false);
                    let _ = std::fs::set_permissions(&p, perms);
                }
                let _ = std::fs::remove_file(&p);
            }
        }
    }
    let _ = std::fs::remove_dir_all(path);
}

pub fn cleanup_steamcmd_item_artifacts(steamcmd_exe: &Path, app_id: &str, item_id: &str) {
    let root = steamcmd_root(steamcmd_exe);
    let paths = [
        root.join("steamapps")
            .join("workshop")
            .join("content")
            .join(app_id)
            .join(item_id),
        root.join("steamapps")
            .join("workshop")
            .join("downloading")
            .join(app_id)
            .join(item_id),
        root.join("steamapps")
            .join("workshop")
            .join("downloads")
            .join(app_id)
            .join(item_id),
    ];
    for p in paths {
        if p.exists() {
            force_remove_dir_all(&p);
        }
    }
}

pub fn import_existing_folder(
    src_dir: &Path,
    dest_root: &Path,
    naming: FolderNaming,
    title: &str,
    item_id: &str,
    move_instead_of_copy: bool,
) -> Result<PathBuf, String> {
    std::fs::create_dir_all(dest_root).map_err(|e| {
        format!(
            "Could not create output folder '{}': {e}",
            dest_root.display()
        )
    })?;

    let dst_dir = resolve_destination_dir(dest_root, naming, title, item_id);

    // Same directory check (case-insensitive canonical comparison)
    if let (Ok(cs), Ok(cd)) = (
        std::fs::canonicalize(src_dir),
        std::fs::canonicalize(&dst_dir),
    ) {
        if cs == cd {
            return Ok(dst_dir);
        }
    }

    if dst_dir.exists() {
        return Err(
            "A wallpaper already exists in that folder. Keep it or choose another item.".into(),
        );
    }
    if move_instead_of_copy && std::fs::rename(src_dir, &dst_dir).is_ok() {
        return Ok(dst_dir);
    }

    copy_dir_recursive(src_dir, &dst_dir)?;
    if move_instead_of_copy {
        force_remove_dir_all(src_dir);
    }
    Ok(dst_dir)
}

pub fn download_workshop_item<FLog, FProg>(
    req: &DownloadRequest,
    cancel: &AtomicBool,
    mut on_log: FLog,
    mut on_progress: FProg,
) -> Result<DownloadOutcome, DownloadError>
where
    FLog: FnMut(String),
    FProg: FnMut(u64, u64, String),
{
    if req.app_id != "431960"
        || req.item_id.is_empty()
        || !req.item_id.bytes().all(|b| b.is_ascii_digit())
    {
        return Err(DownloadError::Failed(
            "Expected a Wallpaper Engine item ID.".into(),
        ));
    }
    if !req.steamcmd_exe.is_file() {
        return Err(DownloadError::Failed(
            "steamcmd.exe was not found. Click Setup SteamCMD first.".into(),
        ));
    }

    let detected_account = detect_cached_steam_account(&req.steamcmd_exe);
    let login_user = req
        .steam_username
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .or_else(|| detected_account.clone())
        .unwrap_or_else(|| "anonymous".to_string());

    if login_user == "anonymous" {
        on_log(format!(
            "Running SteamCMD (+login anonymous +workshop_download_item {} {})",
            req.app_id, req.item_id
        ));
        on_progress(
            0,
            req.expected_bytes,
            "Connecting to Steam (anonymous)...".into(),
        );
    } else {
        on_log(format!(
            "Using saved Steam login '{login_user}' (+workshop_download_item {} {})",
            req.app_id, req.item_id
        ));
        on_progress(
            0,
            req.expected_bytes,
            format!("Connecting to Steam as {login_user}..."),
        );
    }

    let content_log = content_log_path(&req.steamcmd_exe);
    let content_log_offset = file_len_or_zero(&content_log);
    let workshop_log = steamcmd_root(&req.steamcmd_exe).join("logs/workshop_log.txt");
    let workshop_offset = file_len_or_zero(&workshop_log);

    let mut cmd = Command::new(&req.steamcmd_exe);
    cmd.args([
        "+login",
        &login_user,
        "+workshop_download_item",
        &req.app_id,
        &req.item_id,
        "+quit",
    ])
    .current_dir(steamcmd_root(&req.steamcmd_exe))
    .stdin(Stdio::null())
    .stdout(Stdio::piped())
    .stderr(Stdio::piped())
    .creation_flags(CREATE_NO_WINDOW | 0x4000);

    let mut child = cmd
        .spawn()
        .map_err(|e| DownloadError::Failed(format!("Failed to start SteamCMD: {e}")))?;

    // The Workshop can exit while the reader threads are blocked. Scope only
    // this download's process tree to its lifetime, never the wallpaper player.
    let _job = download_job(&child).map_err(|e| {
        let _ = child.kill();
        let _ = child.wait();
        DownloadError::Failed(format!("Cannot manage SteamCMD lifetime: {e}"))
    })?;
    let captured_lines = Arc::new(Mutex::new(Vec::<String>::new()));

    let stdout_thread = child.stdout.take().map(|stdout| {
        let lines = Arc::clone(&captured_lines);
        std::thread::spawn(move || read_stream_lines(stdout, lines))
    });
    let stderr_thread = child.stderr.take().map(|stderr| {
        let lines = Arc::clone(&captured_lines);
        std::thread::spawn(move || read_stream_lines(stderr, lines))
    });

    let downloading_dir =
        workshop_downloading_dir(&req.steamcmd_exe, &req.app_id).join(&req.item_id);
    let downloading_app_dir = workshop_downloading_dir(&req.steamcmd_exe, &req.app_id);
    let content_dir = workshop_content_dir(&req.steamcmd_exe, &req.app_id).join(&req.item_id);

    let mut last_log_idx = 0usize;
    let mut last_status = String::from("Starting SteamCMD...");
    let started = Instant::now();
    let mut last_bytes = 0u64;
    let mut saw_downloading = false;

    loop {
        if cancel.load(Ordering::Relaxed) {
            let _ = child.kill();
            let _ = child.wait();
            return Err(DownloadError::Cancelled);
        }

        // Drain any new stdout/stderr lines
        {
            let guard = captured_lines.lock().unwrap();
            while last_log_idx < guard.len() {
                let line = guard[last_log_idx].clone();
                last_log_idx += 1;
                if let Some(status) = summarize_steamcmd_line(&line) {
                    if status.to_ascii_lowercase().contains("download") {
                        saw_downloading = true;
                    }
                    last_status = status;
                }
                on_log(line);
            }
        }

        // Check folder growth in SteamCMD's downloading/content directory
        let current_bytes = if downloading_dir.is_dir() {
            saw_downloading = true;
            dir_size_bytes(&downloading_dir)
        } else if downloading_app_dir.is_dir() {
            let b = dir_size_bytes(&downloading_app_dir);
            if b > 0 {
                saw_downloading = true;
            }
            b
        } else if saw_downloading && content_dir.is_dir() {
            dir_size_bytes(&content_dir)
        } else {
            0
        };

        if current_bytes > last_bytes {
            last_bytes = current_bytes;
        }
        let elapsed = started.elapsed().as_secs();
        let display_status = if last_bytes > 0 && req.expected_bytes > 0 {
            let pct = ((last_bytes as f64 / req.expected_bytes as f64) * 100.0).clamp(0.0, 99.0);
            format!(
                "Downloading... {:.0}% ({} / {})",
                pct,
                crate::parser::format_bytes(last_bytes),
                crate::parser::format_bytes(req.expected_bytes)
            )
        } else if last_bytes > 0 {
            format!("Downloading... {}", crate::parser::format_bytes(last_bytes))
        } else if elapsed >= 3 && last_status == "Starting SteamCMD..." {
            "SteamCMD is updating or logging in...".into()
        } else {
            last_status.clone()
        };
        on_progress(last_bytes, req.expected_bytes, display_status);

        match child.try_wait() {
            Ok(Some(_status)) => break,
            Ok(None) => std::thread::sleep(Duration::from_millis(180)),
            Err(e) => {
                let _ = child.kill();
                return Err(DownloadError::Failed(format!(
                    "Failed waiting for SteamCMD: {e}"
                )));
            }
        }
    }

    if let Some(t) = stdout_thread {
        let _ = t.join();
    }
    if let Some(t) = stderr_thread {
        let _ = t.join();
    }

    let all_lines = captured_lines.lock().unwrap().clone();
    while last_log_idx < all_lines.len() {
        on_log(all_lines[last_log_idx].clone());
        last_log_idx += 1;
    }

    // Check output for success path or error classification
    if let Some(path) = parse_success_path(&all_lines, &req.item_id) {
        if path.is_dir()
            && path
                .canonicalize()
                .ok()
                .zip(content_dir.canonicalize().ok())
                .is_some_and(|(a, b)| a == b)
        {
            return finalize_download(req, &path, &mut on_log, &mut on_progress);
        }
    }

    // Fallback check if SteamCMD completed and placed files at the standard path
    let combined = all_lines.join("\n");
    let combined_lower = combined.to_ascii_lowercase();
    if content_dir.is_dir() && !combined_lower.contains("error! download item") {
        let has_files = std::fs::read_dir(&content_dir)
            .map(|mut rd| rd.next().is_some())
            .unwrap_or(false);
        if has_files {
            return finalize_download(req, &content_dir, &mut on_log, &mut on_progress);
        }
    }

    let content_log_delta = read_tail_since(&content_log, content_log_offset);
    if read_tail_since(&workshop_log, workshop_offset).contains("Missing decryption key") {
        return Err(DownloadError::Failed("Steam denied access. Sign in with a Steam account that has access to Wallpaper Engine.".into()));
    }
    if !content_log_delta.is_empty()
        && content_log_delta
            .to_ascii_lowercase()
            .contains("access denied")
    {
        on_log("Steam content_log reported: Access Denied (sign-in required for this app).".into());
    }

    Err(classify_error(
        &all_lines,
        &content_log_delta,
        &req.item_id,
        &login_user,
    ))
}

fn finalize_download<FLog, FProg>(
    req: &DownloadRequest,
    downloaded_dir: &Path,
    on_log: &mut FLog,
    on_progress: &mut FProg,
) -> Result<DownloadOutcome, DownloadError>
where
    FLog: FnMut(String),
    FProg: FnMut(u64, u64, String),
{
    on_progress(
        req.expected_bytes,
        req.expected_bytes,
        "Moving to output folder...".into(),
    );
    let move_files = !req.keep_cache;
    let saved_dir = import_existing_folder(
        downloaded_dir,
        &req.dest_root,
        req.naming,
        &req.title,
        &req.item_id,
        move_files,
    )
    .map_err(DownloadError::Failed)?;

    if move_files {
        // Ensure zero duplicate files remain anywhere inside SteamCMD's workshop folders
        let is_same_dir = std::fs::canonicalize(&saved_dir)
            .ok()
            .zip(std::fs::canonicalize(downloaded_dir).ok())
            .map(|(a, b)| a == b)
            .unwrap_or(false);
        if !is_same_dir {
            cleanup_steamcmd_item_artifacts(&req.steamcmd_exe, &req.app_id, &req.item_id);
        }
    }

    if !saved_dir.join(".luma-id").exists() {
        let _ = std::fs::write(saved_dir.join(".luma-id"), &req.item_id);
    }
    let total_bytes = dir_size_bytes(&saved_dir);
    on_log(format!(
        "Saved item {} to {} ({})",
        req.item_id,
        saved_dir.display(),
        crate::parser::format_bytes(total_bytes)
    ));
    on_progress(total_bytes, total_bytes, "Download complete!".into());

    Ok(DownloadOutcome {
        item_id: req.item_id.clone(),
        saved_dir,
        total_bytes,
    })
}

fn read_stream_lines<R: Read>(stream: R, out: Arc<Mutex<Vec<String>>>) {
    let mut reader = BufReader::new(stream);
    let mut buf = Vec::<u8>::with_capacity(256);
    loop {
        buf.clear();
        let mut byte = [0u8; 1];
        let mut got_any = false;
        loop {
            match reader.read(&mut byte) {
                Ok(0) => break,
                Ok(_) => {
                    got_any = true;
                    if byte[0] == b'\n' || byte[0] == b'\r' {
                        break;
                    }
                    buf.push(byte[0]);
                    if buf.len() >= 4096 {
                        break;
                    }
                }
                Err(_) => break,
            }
        }
        if !got_any {
            break;
        }
        let line = String::from_utf8_lossy(&buf)
            .replace('\0', "")
            .trim()
            .to_string();
        if !line.is_empty() {
            let mut guard = out.lock().unwrap();
            if guard.len() > 2000 {
                guard.drain(0..500);
            }
            guard.push(line);
        }
    }
}

fn summarize_steamcmd_line(line: &str) -> Option<String> {
    let l = line.to_ascii_lowercase();
    if l.contains("verifying installation") || l.contains("checking for available updates") {
        Some("Updating SteamCMD...".into())
    } else if l.contains("logging in user") || l.contains("connecting anonymously") {
        Some("Logging into Steam...".into())
    } else if l.contains("downloading item") {
        Some("Downloading wallpaper from Steam...".into())
    } else if l.contains("update state") {
        Some(line.to_string())
    } else if l.contains("success. downloaded item") {
        Some("Download finished. Organizing files...".into())
    } else {
        None
    }
}

fn parse_success_path(lines: &[String], item_id: &str) -> Option<PathBuf> {
    let needle = format!("downloaded item {item_id} to \"");
    for line in lines.iter().rev() {
        let lower = line.to_ascii_lowercase();
        if let Some(pos) = lower.find(&needle) {
            let start = pos + needle.len();
            let rest = &line[start..];
            if let Some(end) = rest.find('"') {
                return Some(PathBuf::from(&rest[..end]));
            }
        }
    }
    None
}

fn classify_error(
    lines: &[String],
    content_log_delta: &str,
    item_id: &str,
    login_user: &str,
) -> DownloadError {
    let lower = format!("{}\n{}", lines.join("\n"), content_log_delta).to_ascii_lowercase();

    // Wallpaper Engine (431960) rejects anonymous manifest requests with 'Access Denied'
    // in content_log.txt even when stdout prints '(No Connection)'. Check auth FIRST.
    if lower.contains("no subscription")
        || lower.contains("access denied")
        || lower.contains("failed to get password")
        || lower.contains("invalid password")
        || lower.contains("two-factor")
        || lower.contains("steam guard")
        || lower.contains("needs login")
        || lower.contains("logged in elsewhere")
        || lower.contains("expired")
        || (login_user == "anonymous" && lower.contains("failed (no connection)"))
    {
        if login_user == "anonymous" {
            return DownloadError::NeedsAuth(format!(
                "Steam requires your Steam account to download this wallpaper (anonymous downloads are blocked). Sign in to Steam in Luma to continue."
            ));
        }
        return DownloadError::NeedsAuth(format!(
            "Your saved Steam login ('{login_user}') needs to be refreshed. Click 'Sign in' to log in again."
        ));
    }

    if lower.contains("timeout") || lower.contains("no connection") {
        return DownloadError::Failed(
            "SteamCMD could not reach Steam servers. Check your internet/VPN and retry.".into(),
        );
    }

    if lower.contains("not enough disk space") {
        return DownloadError::Failed(
            "Not enough free disk space to download this wallpaper.".into(),
        );
    }

    if let Some(err_line) = lines.iter().rev().find(|l| {
        let ll = l.to_ascii_lowercase();
        ll.contains("error!") || ll.contains("failed")
    }) {
        return DownloadError::Failed(format!("SteamCMD error: {err_line}"));
    }

    DownloadError::Failed(format!(
        "SteamCMD exited without downloading item {item_id}. Expand Show Log for details."
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_steamcmd_success_line() {
        let lines = vec![
            "Downloading item 3858751456 ...".to_string(),
            r#"Success. Downloaded item 3858751456 to "C:\Users\Example\Downloads\steamcmd\steamapps\workshop\content\431960\3858751456" (103923193 bytes)"#.to_string(),
        ];
        assert_eq!(
            parse_success_path(&lines, "3858751456"),
            Some(PathBuf::from(
                r"C:\Users\Example\Downloads\steamcmd\steamapps\workshop\content\431960\3858751456"
            ))
        );
    }

    #[test]
    fn classifies_auth_error() {
        let lines = vec!["ERROR! Download item 12345 failed (Access Denied).".into()];
        assert!(matches!(
            classify_error(&lines, "", "12345", "anonymous"),
            DownloadError::NeedsAuth(_)
        ));
    }

    #[test]
    fn classifies_anonymous_no_connection_access_denied() {
        let lines = vec!["ERROR! Download item 3717016578 failed (No Connection).".into()];
        let content_log =
            "CDepotDownloadMgr::BYldRequestDepotManifest: Failed to get manifest request code, 'Access Denied'";
        assert!(matches!(
            classify_error(&lines, content_log, "3717016578", "anonymous"),
            DownloadError::NeedsAuth(_)
        ));
    }

    #[test]
    fn parses_cached_account_from_vdf() {
        let sample = r#"
"InstallConfigStore"
{
    "Software"
    {
        "Valve"
        {
            "Steam"
            {
                "Accounts"
                {
                    "example_account"
                    {
                        "SteamID"		"00000000000000000"
                    }
                }
            }
        }
    }
}
"#;
        assert_eq!(
            parse_cached_account_from_vdf(sample),
            Some("example_account".to_string())
        );
    }
}

fn download_job(child: &std::process::Child) -> std::io::Result<std::os::windows::io::OwnedHandle> {
    use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
    use windows_sys::Win32::System::JobObjects::*;
    unsafe {
        let raw = CreateJobObjectW(std::ptr::null(), std::ptr::null());
        if raw.is_null() { return Err(std::io::Error::last_os_error()); }
        let job = OwnedHandle::from_raw_handle(raw);
        let mut info: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = std::mem::zeroed();
        info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        if SetInformationJobObject(raw, JobObjectExtendedLimitInformation, (&info as *const _) as _, std::mem::size_of_val(&info) as _) == 0
            || AssignProcessToJobObject(raw, child.as_raw_handle()) == 0 {
            return Err(std::io::Error::last_os_error());
        }
        Ok(job)
    }
}

#[cfg(test)]
#[test]
fn closing_download_job_reaps_its_child() {
    let mut child = Command::new("cmd.exe").args(["/d","/q","/k"])
        .creation_flags(CREATE_NO_WINDOW).stdin(Stdio::piped())
        .stdout(Stdio::null()).stderr(Stdio::null()).spawn().unwrap();
    let job=download_job(&child).unwrap();
    assert!(child.try_wait().unwrap().is_none());
    drop(job);
    for _ in 0..100 {
        if child.try_wait().unwrap().is_some() {return;}
        std::thread::sleep(Duration::from_millis(10));
    }
    let _=child.kill();
    panic!("Download child outlived the job");
}
