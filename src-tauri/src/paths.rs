//! Per-user app folders. Nothing here ever lives inside the repo or a synced
//! project folder: certificates, ACME keys and Jellyfin data stay in the OS
//! app-data location.

use std::path::{Component, Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

#[derive(Debug, Clone)]
pub struct AppPaths {
    /// Settings JSON.
    pub config: PathBuf,
    /// Persistent data: ACME account + certificates, Jellyfin install and data.
    pub data: PathBuf,
}

/// Qualifier / organisation / application used by YarmiplayServerTV.
const LEGACY_PROJECT: (&str, &str, &str) = ("com", "Yarmiplay", "YarmiplayServerTV");
/// New folders so this test build sits next to YarmiplayServerTV.
const PROJECT: (&str, &str, &str) = ("com", "Comfyplay", "Comfyplay Server");

impl AppPaths {
    pub fn resolve() -> Self {
        if let Some(root) = home_override() {
            return Self {
                config: root.join("config"),
                data: root.join("data"),
            };
        }
        // A packaged app's new AppData files land in a hidden per-package copy
        // that Explorer doesn't see, so the Store copy keeps everything in its
        // own LocalState folder, which Windows removes on uninstall.
        if let Some(family) = package_family() {
            let base = directories::BaseDirs::new().expect("no home directory");
            let root = base
                .data_local_dir()
                .join("Packages")
                .join(family)
                .join("LocalState");
            return Self {
                config: root.join("config"),
                data: root.join("data"),
            };
        }
        let dirs = directories::ProjectDirs::from(PROJECT.0, PROJECT.1, PROJECT.2)
            .expect("no home directory");
        Self {
            config: dirs.config_dir().to_path_buf(),
            data: dirs.data_local_dir().to_path_buf(),
        }
    }

    /// Copy YarmiplayServerTV settings and data into the new folders.
    /// The old folders stay in place so that install can still run.
    /// Returns true when settings or data were copied from the old folders.
    pub fn migrate_legacy_copy(&self) -> bool {
        if home_override().is_some() || package_family().is_some() {
            return false;
        }
        let Some(legacy) = directories::ProjectDirs::from(
            LEGACY_PROJECT.0,
            LEGACY_PROJECT.1,
            LEGACY_PROJECT.2,
        ) else {
            return false;
        };
        let copied_config = copy_tree_if_empty(legacy.config_dir(), &self.config);
        let copied_data = copy_tree_if_empty(legacy.data_local_dir(), &self.data);
        copied_config || copied_data
    }

    pub fn settings_file(&self) -> PathBuf {
        self.config.join("settings.json")
    }

    /// Syncplay devices the host approved, and this server's device-key id.
    pub fn syncplay_devices_file(&self) -> PathBuf {
        self.config.join("syncplay-devices.json")
    }

    /// The last sort of each Jellyfin folder, for undo.
    pub fn sort_log_file(&self) -> PathBuf {
        self.config.join("jellyfin-sort-log.json")
    }

    pub fn acme_dir(&self) -> PathBuf {
        self.data.join("acme")
    }

    pub fn jellyfin_root(&self) -> PathBuf {
        self.data.join("jellyfin")
    }

    pub fn logs_dir(&self) -> PathBuf {
        self.data.join("logs")
    }

    /// File relay chunks; wiped at startup.
    pub fn relay_cache_dir(&self) -> PathBuf {
        self.data.join("relay-cache")
    }

    pub fn ensure(&self) -> std::io::Result<()> {
        std::fs::create_dir_all(&self.config)?;
        std::fs::create_dir_all(&self.data)?;
        restrict_dir(&self.config);
        restrict_dir(&self.data);
        Ok(())
    }
}

fn home_override() -> Option<PathBuf> {
    for key in ["COMFYPLAY_SERVER_HOME", "YARMIPLAYSERVERTV_HOME"] {
        if let Ok(root) = std::env::var(key) {
            let root = PathBuf::from(root);
            let root = if is_rooted(&root) {
                root
            } else {
                std::env::current_dir()
                    .map(|cwd| resolve_against(&cwd, &root))
                    .unwrap_or(root)
            };
            return Some(root);
        }
    }
    None
}

fn dir_is_empty(path: &Path) -> bool {
    match std::fs::read_dir(path) {
        Ok(mut entries) => entries.next().is_none(),
        Err(_) => true,
    }
}

/// Copy `src` into `dst` when `dst` is missing or empty. Never deletes `src`.
/// Returns true when a copy ran.
pub fn copy_tree_if_empty(src: &Path, dst: &Path) -> bool {
    if !src.is_dir() {
        return false;
    }
    if dst.exists() && !dir_is_empty(dst) {
        return false;
    }
    if let Err(e) = copy_tree(src, dst) {
        tracing::warn!(error = %e, from = %src.display(), to = %dst.display(), "could not copy legacy app data");
        false
    } else {
        tracing::info!(from = %src.display(), to = %dst.display(), "copied YarmiplayServerTV data; the old folder was left in place");
        true
    }
}

fn copy_tree(src: &Path, dst: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(dst)?;
    restrict_dir(dst);
    for entry in std::fs::read_dir(src)? {
        let entry = entry?;
        let from = entry.path();
        let to = dst.join(entry.file_name());
        let kind = entry.file_type()?;
        if kind.is_dir() {
            if let Err(e) = copy_tree(&from, &to) {
                tracing::warn!(error = %e, path = %from.display(), "could not copy a legacy folder");
            }
        } else if kind.is_file() {
            if let Some(parent) = to.parent() {
                std::fs::create_dir_all(parent)?;
            }
            if let Err(e) = std::fs::copy(&from, &to) {
                tracing::warn!(error = %e, path = %from.display(), "could not copy a legacy file");
            }
        }
    }
    Ok(())
}

/// The package family name when running from the Microsoft Store package
/// (MSIX), None for every other install.
pub fn package_family() -> Option<&'static str> {
    static FAMILY: std::sync::OnceLock<Option<String>> = std::sync::OnceLock::new();
    FAMILY.get_or_init(read_package_family).as_deref()
}

#[cfg(windows)]
fn read_package_family() -> Option<String> {
    use windows_sys::Win32::Foundation::ERROR_INSUFFICIENT_BUFFER;
    use windows_sys::Win32::Storage::Packaging::Appx::GetCurrentPackageFamilyName;
    let mut len = 0u32;
    // APPMODEL_ERROR_NO_PACKAGE when not packaged.
    let probe = unsafe { GetCurrentPackageFamilyName(&mut len, std::ptr::null_mut()) };
    if probe != ERROR_INSUFFICIENT_BUFFER || len == 0 {
        return None;
    }
    let mut buf = vec![0u16; len as usize];
    if unsafe { GetCurrentPackageFamilyName(&mut len, buf.as_mut_ptr()) } != 0 {
        return None;
    }
    buf.truncate(len.saturating_sub(1) as usize);
    Some(String::from_utf16_lossy(&buf))
}

#[cfg(not(windows))]
fn read_package_family() -> Option<String> {
    None
}

/// Written by distribution packages whose package manager updates the app
/// (their name, e.g. `debian`). A file rather than an environment variable
/// because the login entry starts the binary directly, bypassing any wrapper.
pub const MANAGED_BY_FILE: &str = "/usr/lib/yarmiplayservertv/managed-by";

/// Who updates this copy, when it isn't the app's own updater:
/// "microsoft-store", "snap", or the contents of [`MANAGED_BY_FILE`].
pub fn managed_by() -> Option<&'static str> {
    static MANAGED: std::sync::OnceLock<Option<String>> = std::sync::OnceLock::new();
    MANAGED
        .get_or_init(|| {
            managed_by_from(package_family(), std::env::var_os("SNAP").is_some(), || {
                std::fs::read_to_string(MANAGED_BY_FILE).ok()
            })
        })
        .as_deref()
}

fn managed_by_from(
    package_family: Option<&str>,
    snap: bool,
    marker: impl FnOnce() -> Option<String>,
) -> Option<String> {
    if package_family.is_some() {
        return Some("microsoft-store".into());
    }
    if snap {
        return Some("snap".into());
    }
    if !cfg!(target_os = "linux") {
        return None;
    }
    let name = marker()?.trim().to_ascii_lowercase();
    let valid = !name.is_empty()
        && name.len() <= 32
        && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '-');
    Some(if valid {
        name
    } else {
        "package-manager".into()
    })
}

/// The Snap carries the pinned Jellyfin itself, so nothing executable is
/// downloaded into the sandbox at runtime.
pub fn sandboxed() -> bool {
    managed_by() == Some("snap")
}

/// Owner-only permissions where the OS supports it (Windows app-data is already per-user).
pub fn restrict_dir(path: &std::path::Path) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o700));
    }
    #[cfg(not(unix))]
    let _ = path;
}

/// True when `path` is rooted: an absolute path, or a Windows drive path
/// (`X:\` / `X:/`) even when this check runs on another OS.
pub fn is_rooted(path: &Path) -> bool {
    if path.is_absolute() {
        return true;
    }
    let s = path.to_string_lossy();
    let b = s.as_bytes();
    b.len() >= 3 && b[0].is_ascii_alphabetic() && b[1] == b':' && (b[2] == b'\\' || b[2] == b'/')
}

/// Join `path` onto `base` when it is empty or relative; absolute paths stay.
/// `.` and `..` are collapsed lexically without touching the process cwd.
pub fn resolve_against(base: &Path, path: &Path) -> PathBuf {
    let joined = if path.as_os_str().is_empty() || !is_rooted(path) {
        base.join(path)
    } else {
        path.to_path_buf()
    };
    collapse_lexically(&joined)
}

/// Empty stays empty; a relative user path is resolved under the data dir.
pub fn resolve_user_path(data_dir: &Path, raw: &str) -> PathBuf {
    let raw = raw.trim();
    if raw.is_empty() {
        return PathBuf::new();
    }
    resolve_against(data_dir, Path::new(raw))
}

fn collapse_lexically(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for c in path.components() {
        match c {
            Component::CurDir => {}
            Component::ParentDir => {
                let _ = out.pop();
            }
            other => out.push(other.as_os_str()),
        }
    }
    out
}

/// Refuse a non-rooted directory, create it, and prove it is writable.
pub fn ensure_writable(dir: &Path) -> Result<PathBuf, String> {
    if !is_rooted(dir) {
        return Err(format!(
            "refusing a relative data folder ({}); the app needs an absolute path so a service launch cannot write into the working directory",
            dir.display()
        ));
    }
    std::fs::create_dir_all(dir).map_err(|e| format!("create {}: {e}", dir.display()))?;
    use std::sync::atomic::{AtomicU64, Ordering};
    static SEQ: AtomicU64 = AtomicU64::new(0);
    let n = SEQ.fetch_add(1, Ordering::Relaxed);
    let probe = dir.join(format!(
        ".yarmiplayservertv-write-{}-{n}",
        std::process::id()
    ));
    match std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&probe)
    {
        Ok(_) => {
            let _ = std::fs::remove_file(&probe);
            Ok(dir.to_path_buf())
        }
        Err(e) => Err(format!("{} is not writable: {e}", dir.display())),
    }
}

/// Result of loading a JSON document that must survive a crash.
#[derive(Debug, Clone)]
pub struct DurableLoad<T> {
    pub value: Option<T>,
    pub absent: bool,
    pub warning: Option<String>,
    pub allow_persist: bool,
}

fn backup_path(path: &Path) -> PathBuf {
    let mut s = path.as_os_str().to_os_string();
    s.push(".bak");
    PathBuf::from(s)
}

fn is_blank(bytes: &[u8]) -> bool {
    bytes.is_empty() || bytes.iter().all(|&b| b == 0)
}

fn previous_for_backup(path: &Path) -> Option<Vec<u8>> {
    let bytes = std::fs::read(path).ok()?;
    if is_blank(&bytes) {
        None
    } else {
        Some(bytes)
    }
}

fn unix_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn quarantine(path: &Path) -> Result<PathBuf, String> {
    let secs = unix_secs();
    let mut dest = {
        let mut s = path.as_os_str().to_os_string();
        s.push(format!(".corrupt-{secs}"));
        PathBuf::from(s)
    };
    let mut n = 1u32;
    while dest.exists() {
        dest = {
            let mut s = path.as_os_str().to_os_string();
            s.push(format!(".corrupt-{secs}-{n}"));
            PathBuf::from(s)
        };
        n += 1;
    }
    std::fs::rename(path, &dest).map_err(|e| format!("quarantine {}: {e}", path.display()))?;
    Ok(dest)
}

fn leftover_temps(path: &Path) -> Vec<PathBuf> {
    let Some(parent) = path.parent() else {
        return Vec::new();
    };
    let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
        return Vec::new();
    };
    let prefix = format!("{name}.");
    let mut found: Vec<(std::time::SystemTime, PathBuf)> = Vec::new();
    let Ok(entries) = std::fs::read_dir(parent) else {
        return Vec::new();
    };
    for entry in entries.flatten() {
        let fname = entry.file_name();
        let Some(fname) = fname.to_str() else { continue };
        // write_atomic names temps `<file>.<pid>.<seq>.tmp` via with_extension,
        // which replaces the original extension: `settings.json` → `settings.json.<pid>.<seq>.tmp`
        // is actually `settings.json.<pid>.<seq>.tmp` only if we used with_file_name.
        // Current naming: path.with_extension("{ext}.{pid}.{seq}.tmp") so
        // `settings.json` becomes `settings.json.<pid>.<seq>.tmp`? 
        // with_extension replaces the extension: settings.json → settings.{json.pid.seq.tmp}
        // Wait: with_extension("json.PID.SEQ.tmp") on settings.json yields settings.json.PID.SEQ.tmp
        // because the new extension is "json.PID.SEQ.tmp". Yes.
        if fname.ends_with(".tmp") && (fname.starts_with(&prefix) || fname.starts_with(name)) {
            let meta = entry.metadata().ok();
            let mtime = meta
                .and_then(|m| m.modified().ok())
                .unwrap_or(SystemTime::UNIX_EPOCH);
            found.push((mtime, entry.path()));
        }
    }
    found.sort_by_key(|a| std::cmp::Reverse(a.0));
    found.into_iter().map(|(_, p)| p).collect()
}

fn try_parse_file<T>(path: &Path, parse: &impl Fn(&[u8]) -> Option<T>) -> Option<T> {
    let bytes = std::fs::read(path).ok()?;
    if is_blank(&bytes) {
        return None;
    }
    parse(&bytes)
}

fn first_fallback<T>(path: &Path, parse: &impl Fn(&[u8]) -> Option<T>) -> Option<(T, &'static str)> {
    let bak = backup_path(path);
    if let Some(v) = try_parse_file(&bak, parse) {
        return Some((v, "backup"));
    }
    for tmp in leftover_temps(path) {
        if let Some(v) = try_parse_file(&tmp, parse) {
            return Some((v, "temporary file"));
        }
    }
    None
}

fn restore_primary<T>(path: &Path, value: &T, encode: impl Fn(&T) -> Result<Vec<u8>, String>) -> Result<(), String> {
    let bytes = encode(value)?;
    write_durable(path, &bytes, true)
}

/// Load a document, recovering from `.bak` or a leftover temp file when the
/// primary is missing, truncated, zeroed or otherwise unreadable.
pub fn load_durable<T>(
    path: &Path,
    parse: impl Fn(&[u8]) -> Option<T>,
    encode: impl Fn(&T) -> Result<Vec<u8>, String>,
) -> DurableLoad<T> {
    if !is_rooted(path) {
        return DurableLoad {
            value: None,
            absent: false,
            warning: Some(format!(
                "refusing a relative path ({}); settings stay in memory",
                path.display()
            )),
            allow_persist: false,
        };
    }
    match std::fs::read(path) {
        Ok(bytes) => {
            if let Some(v) = parse(&bytes).filter(|_| !is_blank(&bytes)) {
                return DurableLoad {
                    value: Some(v),
                    absent: false,
                    warning: None,
                    allow_persist: true,
                };
            }
            // Truncated, zeroed or corrupt: move aside, then restore.
            let quarantined = quarantine(path).ok();
            if let Some((v, from)) = first_fallback(path, &parse) {
                let warning = format!(
                    "{} was damaged and moved aside{}; restored from the {from}",
                    path.display(),
                    quarantined
                        .as_ref()
                        .map(|p| format!(" as {}", p.display()))
                        .unwrap_or_default()
                );
                tracing::warn!("{warning}");
                if let Err(e) = restore_primary(path, &v, &encode) {
                    tracing::warn!(error = %e, "could not restore {}", path.display());
                    return DurableLoad {
                        value: Some(v),
                        absent: false,
                        warning: Some(warning),
                        allow_persist: false,
                    };
                }
                DurableLoad {
                    value: Some(v),
                    absent: false,
                    warning: Some(warning),
                    allow_persist: true,
                }
            } else {
                let warning = format!(
                    "{} was damaged and moved aside{}; no backup could be read, so nothing will overwrite it",
                    path.display(),
                    quarantined
                        .as_ref()
                        .map(|p| format!(" as {}", p.display()))
                        .unwrap_or_default()
                );
                tracing::warn!("{warning}");
                DurableLoad {
                    value: None,
                    absent: false,
                    warning: Some(warning),
                    allow_persist: false,
                }
            }
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            if let Some((v, from)) = first_fallback(path, &parse) {
                let warning = format!(
                    "{} is missing; restored from the {from}",
                    path.display()
                );
                tracing::warn!("{warning}");
                let persist = restore_primary(path, &v, &encode).is_ok();
                DurableLoad {
                    value: Some(v),
                    absent: false,
                    warning: Some(warning),
                    allow_persist: persist,
                }
            } else {
                DurableLoad {
                    value: None,
                    absent: true,
                    warning: None,
                    allow_persist: true,
                }
            }
        }
        Err(e) => {
            tracing::warn!(error = %e, "could not read {}", path.display());
            if let Some((v, from)) = first_fallback(path, &parse) {
                DurableLoad {
                    value: Some(v),
                    absent: false,
                    warning: Some(format!(
                        "{} could not be read ({e}); using the {from} in memory",
                        path.display()
                    )),
                    allow_persist: false,
                }
            } else {
                DurableLoad {
                    value: None,
                    absent: false,
                    warning: Some(format!("{} could not be read: {e}", path.display())),
                    allow_persist: false,
                }
            }
        }
    }
}

fn sync_dir(parent: &Path) {
    #[cfg(unix)]
    {
        match std::fs::File::open(parent) {
            Ok(dir) => {
                if let Err(e) = dir.sync_all() {
                    tracing::warn!(error = %e, "could not flush {}", parent.display());
                }
            }
            Err(e) => tracing::warn!(error = %e, "could not open {} to flush", parent.display()),
        }
    }
    #[cfg(not(unix))]
    let _ = parent;
}

fn replace_file(tmp: &Path, path: &Path) -> Result<(), String> {
    #[cfg(windows)]
    {
        use std::os::windows::ffi::OsStrExt;
        use windows_sys::Win32::Storage::FileSystem::{
            MoveFileExW, MOVEFILE_REPLACE_EXISTING, MOVEFILE_WRITE_THROUGH,
        };
        let from: Vec<u16> = tmp.as_os_str().encode_wide().chain(Some(0)).collect();
        let to: Vec<u16> = path.as_os_str().encode_wide().chain(Some(0)).collect();
        let ok = unsafe {
            MoveFileExW(
                from.as_ptr(),
                to.as_ptr(),
                MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH,
            )
        };
        if ok == 0 {
            return Err(format!(
                "rename to {}: {}",
                path.display(),
                std::io::Error::last_os_error()
            ));
        }
        Ok(())
    }
    #[cfg(not(windows))]
    {
        std::fs::rename(tmp, path).map_err(|e| format!("rename to {}: {e}", path.display()))
    }
}

fn write_durable(path: &Path, contents: &[u8], snapshot: bool) -> Result<(), String> {
    use std::io::Write;
    use std::sync::atomic::{AtomicU64, Ordering};
    static SEQ: AtomicU64 = AtomicU64::new(0);
    if !is_rooted(path) {
        return Err(format!(
            "refusing to write a relative path ({}); use an absolute path",
            path.display()
        ));
    }
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| format!("create {}: {e}", parent.display()))?;
    }
    let previous = if snapshot {
        previous_for_backup(path)
    } else {
        None
    };
    let seq = SEQ.fetch_add(1, Ordering::Relaxed);
    let tmp = path.with_extension(format!(
        "{}.{}.{}.tmp",
        path.extension().and_then(|e| e.to_str()).unwrap_or(""),
        std::process::id(),
        seq
    ));
    let write_tmp = || -> Result<(), String> {
        let mut file = std::fs::File::create(&tmp).map_err(|e| format!("write {}: {e}", tmp.display()))?;
        file.write_all(contents)
            .map_err(|e| format!("write {}: {e}", tmp.display()))?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o600));
        }
        file.sync_all()
            .map_err(|e| format!("sync {}: {e}", tmp.display()))?;
        Ok(())
    };
    if let Err(e) = write_tmp() {
        let _ = std::fs::remove_file(&tmp);
        return Err(e);
    }
    if let Some(prev) = previous {
        if let Err(e) = write_durable(&backup_path(path), &prev, false) {
            let _ = std::fs::remove_file(&tmp);
            return Err(e);
        }
    }
    if let Err(e) = replace_file(&tmp, path) {
        let _ = std::fs::remove_file(&tmp);
        return Err(e);
    }
    if let Some(parent) = path.parent() {
        sync_dir(parent);
    }
    Ok(())
}

/// Write via a temp file + rename so a crash never leaves a half-written file.
/// The previous document is kept as `<file>.bak`. Relative paths are refused.
pub fn write_atomic(path: &std::path::Path, contents: &[u8]) -> Result<(), String> {
    write_durable(path, contents, true)
}

#[cfg(test)]
mod tests {
    use super::managed_by_from;
    use super::*;
    use std::path::Path;

    fn parse_json(bytes: &[u8]) -> Option<serde_json::Value> {
        serde_json::from_slice(bytes).ok()
    }

    fn encode_json(v: &serde_json::Value) -> Result<Vec<u8>, String> {
        serde_json::to_vec(v).map_err(|e| e.to_string())
    }

    #[test]
    fn second_write_keeps_previous_document_as_bak() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        write_atomic(&path, br#"{"a":1}"#).unwrap();
        write_atomic(&path, br#"{"a":2}"#).unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), br#"{"a":2}"#);
        assert_eq!(std::fs::read(backup_path(&path)).unwrap(), br#"{"a":1}"#);
    }

    #[test]
    fn zero_filled_file_does_not_replace_backup() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        write_atomic(&path, br#"{"ok":true}"#).unwrap();
        write_atomic(&path, br#"{"ok":false}"#).unwrap();
        std::fs::write(&path, vec![0u8; 32]).unwrap();
        write_atomic(&path, br#"{"ok":"again"}"#).unwrap();
        assert_eq!(
            std::fs::read(backup_path(&path)).unwrap(),
            br#"{"ok":true}"#,
            "a zero-filled primary must not overwrite the good backup"
        );
    }

    #[test]
    fn empty_file_is_kept_aside_and_not_replaced_without_backup() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        std::fs::write(&path, b"").unwrap();
        let loaded = load_durable(&path, parse_json, encode_json);
        assert!(loaded.value.is_none());
        assert!(!loaded.allow_persist);
        assert!(!path.exists(), "the empty file is moved aside");
        let leftovers: Vec<_> = std::fs::read_dir(dir.path())
            .unwrap()
            .flatten()
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .collect();
        assert!(
            leftovers.iter().any(|n| n.contains(".corrupt-")),
            "{leftovers:?}"
        );
    }

    #[test]
    fn truncated_file_is_restored_from_backup_and_quarantined() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("devices.json");
        write_atomic(&path, br#"{"serverId":"abc"}"#).unwrap();
        write_atomic(&path, br#"{"serverId":"abc","n":1}"#).unwrap();
        std::fs::write(&path, br#"{"serverId":"#).unwrap();
        let loaded = load_durable(&path, parse_json, encode_json);
        assert_eq!(loaded.value.unwrap()["serverId"], "abc");
        assert!(loaded.allow_persist);
        assert!(loaded.warning.unwrap().contains("restored from the backup"));
        let restored: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        assert_eq!(restored["serverId"], "abc");
        let leftovers: Vec<_> = std::fs::read_dir(dir.path())
            .unwrap()
            .flatten()
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .collect();
        assert!(leftovers.iter().any(|n| n.contains(".corrupt-")));
    }

    #[test]
    fn leftover_temp_is_used_when_no_backup() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        let tmp = path.with_extension("json.1.0.tmp");
        std::fs::write(&tmp, br#"{"from":"tmp"}"#).unwrap();
        let loaded = load_durable(&path, parse_json, encode_json);
        assert_eq!(loaded.value.unwrap()["from"], "tmp");
        assert!(loaded.warning.unwrap().contains("temporary file"));
        assert!(path.exists());
    }

    #[test]
    fn missing_file_is_absent() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("missing.json");
        let loaded = load_durable(&path, parse_json, encode_json);
        assert!(loaded.absent);
        assert!(loaded.allow_persist);
        assert!(loaded.value.is_none());
    }

    #[test]
    fn relative_paths_are_refused() {
        assert!(!is_rooted(Path::new("settings.json")));
        // Without a drive it depends on the current one, so Windows doesn't take it.
        assert_eq!(is_rooted(Path::new("/tmp/settings.json")), cfg!(unix));
        assert!(is_rooted(Path::new(r"C:\Windows\System32\settings.json")));
        assert!(write_atomic(Path::new("relative.json"), b"{}").is_err());
        let loaded = load_durable(Path::new("relative.json"), parse_json, encode_json);
        assert!(!loaded.allow_persist);
        assert!(ensure_writable(Path::new("relative-dir")).is_err());
    }

    #[test]
    fn relative_user_paths_stay_under_app_data() {
        let data = Path::new("/var/lib/yarmiplayservertv");
        let resolved = resolve_user_path(data, "certs/custom.pem");
        assert_eq!(resolved, data.join("certs/custom.pem"));
        let escaped = resolve_against(data, Path::new("../outside"));
        assert_eq!(escaped, Path::new("/var/lib/outside"));
        assert!(resolve_user_path(data, "").as_os_str().is_empty());
        // A System32 cwd must not pull a relative data path into that folder.
        let cwd = Path::new(r"C:\Windows\System32");
        let under_data = resolve_against(data, Path::new("logs"));
        assert!(under_data.starts_with(data));
        assert!(!under_data.starts_with(cwd));
    }

    #[test]
    fn ensure_writable_accepts_an_absolute_dir() {
        let dir = tempfile::tempdir().unwrap();
        let nested = dir.path().join("data");
        assert_eq!(ensure_writable(&nested).unwrap(), nested);
        assert!(nested.is_dir());
    }

    fn none() -> Option<String> {
        None
    }

    #[test]
    fn managed_by_prefers_the_store_over_the_marker_file() {
        let marker = || Some("debian\n".to_string());
        assert_eq!(
            managed_by_from(Some("Yarmiplay.YarmiplayServerTV_x"), false, marker).as_deref(),
            Some("microsoft-store")
        );
        assert_eq!(managed_by_from(None, true, marker).as_deref(), Some("snap"));
        assert_eq!(managed_by_from(None, false, none), None);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn managed_by_reads_the_marker_file() {
        assert_eq!(
            managed_by_from(None, false, || Some("Debian\n".into())).as_deref(),
            Some("debian")
        );
        assert_eq!(
            managed_by_from(None, false, || Some("<script>".into())).as_deref(),
            Some("package-manager")
        );
        assert_eq!(
            managed_by_from(None, false, || Some("  ".into())).as_deref(),
            Some("package-manager")
        );
    }

    #[test]
    fn copies_legacy_data_and_leaves_the_old_folder() {
        let root = tempfile::tempdir().unwrap();
        let old = root.path().join("old");
        let new = root.path().join("new");
        std::fs::create_dir_all(old.join("nested")).unwrap();
        std::fs::write(old.join("settings.json"), br#"{"server":"keep"}"#).unwrap();
        std::fs::write(old.join("nested").join("syncplay-devices.json"), br#"{"serverId":"abc"}"#)
            .unwrap();
        assert!(copy_tree_if_empty(&old, &new));
        assert_eq!(
            std::fs::read(new.join("settings.json")).unwrap(),
            br#"{"server":"keep"}"#
        );
        assert_eq!(
            std::fs::read(new.join("nested").join("syncplay-devices.json")).unwrap(),
            br#"{"serverId":"abc"}"#
        );
        assert!(old.join("settings.json").is_file());
        std::fs::write(new.join("settings.json"), br#"{"server":"changed"}"#).unwrap();
        assert!(!copy_tree_if_empty(&old, &new));
        assert_eq!(
            std::fs::read(new.join("settings.json")).unwrap(),
            br#"{"server":"changed"}"#
        );
        assert_eq!(
            std::fs::read(old.join("settings.json")).unwrap(),
            br#"{"server":"keep"}"#
        );
    }

    #[cfg(not(target_os = "linux"))]
    #[test]
    fn marker_file_is_linux_only() {
        assert_eq!(managed_by_from(None, false, || Some("debian".into())), None);
    }
}
