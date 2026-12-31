//! "Start with system". The autostart plugin's login entry (the HKCU Run key
//! on Windows) never reaches Windows from the Microsoft Store package, so that
//! copy switches the startup task declared in src-tauri/msix/AppxManifest.xml
//! instead. The Snap keeps the plugin's entry: its autostart folder is inside
//! the snap's home, where snapd looks for the `autostart` file named in
//! snap/snapcraft.yaml. The Windows calls block briefly; keep them off the
//! main thread.
//!
//! On a desktop Windows install the plugin writes the Run command once, when
//! Start with system is turned on, and never looks at it again. An upgrade
//! that moves the exe (the old per-machine MSI lived under Program Files; the
//! NSIS setup installs per-user under Local AppData) leaves that command
//! pointing at a file that is gone, and login silently starts nothing. The
//! desktop copy therefore writes the Run value itself: always the quoted
//! current exe plus `--minimized`, and on every launch it rewrites a stale
//! command. Task Manager's StartupApproved flag is left alone unless the user
//! turns the setting on or off in this app.

use tauri::AppHandle;
#[cfg(not(windows))]
use tauri_plugin_autostart::ManagerExt as _;

/// `--minimized` is what [`launched_at_login`] looks for.
const MINIMIZED_ARG: &str = "--minimized";

pub fn is_enabled(app: &AppHandle) -> bool {
    #[cfg(windows)]
    if crate::paths::package_family().is_some() {
        return startup_task::is_enabled();
    }
    #[cfg(windows)]
    {
        let _ = app;
        return windows_run::is_enabled();
    }
    #[cfg(not(windows))]
    app.autolaunch().is_enabled().unwrap_or(false)
}

/// Returns whether it is on afterwards.
pub fn set(app: &AppHandle, enabled: bool) -> Result<bool, String> {
    #[cfg(windows)]
    if crate::paths::package_family().is_some() {
        return startup_task::set(enabled);
    }
    #[cfg(windows)]
    {
        let _ = app;
        windows_run::set(enabled)?;
        return Ok(windows_run::is_enabled());
    }
    #[cfg(not(windows))]
    {
        let launcher = app.autolaunch();
        let result = if enabled {
            launcher.enable()
        } else {
            launcher.disable()
        };
        result.map_err(|e| e.to_string())?;
        Ok(launcher.is_enabled().unwrap_or(false))
    }
}

/// Whether this run was started at login: the plugin's entry passes
/// `--minimized`, the startup task shows up as the activation kind.
pub fn launched_at_login() -> bool {
    if std::env::args().any(|a| a == MINIMIZED_ARG) {
        return true;
    }
    #[cfg(windows)]
    if crate::paths::package_family().is_some() {
        return startup_task::activated();
    }
    false
}

/// Rewrites a stale Start-with-Windows command so it launches this exe.
/// Does nothing when the setting is off, and never turns a Task Manager
/// disable back on. Debug builds skip this so `tauri dev` cannot retarget a
/// real install's Run value at `target\debug`.
pub fn heal_on_launch(app: &AppHandle) {
    #[cfg(windows)]
    {
        if crate::paths::package_family().is_some() {
            return;
        }
        #[cfg(debug_assertions)]
        {
            let _ = app;
            return;
        }
        #[cfg(not(debug_assertions))]
        {
            let _ = app;
            if let Err(e) = windows_run::heal() {
                tracing::warn!(error = %e, "could not refresh the Start with system entry");
            }
        }
    }
    #[cfg(not(windows))]
    {
        let _ = app;
    }
}

/// Quoted `"exe" --minimized`. Windows needs the quotes when the path has spaces.
pub fn launch_command(exe: &str) -> String {
    format!("\"{}\" {MINIMIZED_ARG}", strip_verbatim_prefix(exe.trim()))
}

fn strip_verbatim_prefix(path: &str) -> String {
    if let Some(rest) = path.strip_prefix(r"\\?\UNC\") {
        format!(r"\\{rest}")
    } else if let Some(rest) = path.strip_prefix(r"\\?\") {
        rest.to_string()
    } else {
        path.to_string()
    }
}

/// The executable a Run command starts, with or without quotes.
pub fn registered_exe(command: &str) -> Option<String> {
    let command = command.trim();
    if command.is_empty() {
        return None;
    }
    if let Some(rest) = command.strip_prefix('"') {
        let end = rest.find('"')?;
        let path = rest[..end].trim();
        return (!path.is_empty()).then(|| path.to_string());
    }
    // Unquoted paths may contain spaces (`C:\Program Files\...`). The plugin
    // wrote `path.exe --minimized`, so the exe ends at the first `.exe`.
    let lower = command.to_ascii_lowercase();
    let idx = lower.find(".exe")?;
    let path = command[..idx + 4].trim();
    (!path.is_empty()).then(|| path.to_string())
}

pub fn paths_equivalent(left: &str, right: &str) -> bool {
    normalize_win_path(left) == normalize_win_path(right)
}

/// True when `command` already starts `exe` with `--minimized`, quoted.
pub fn command_matches_exe(command: &str, exe: &str) -> bool {
    let Some(registered) = registered_exe(command) else {
        return false;
    };
    if !paths_equivalent(&registered, exe) {
        return false;
    }
    let trimmed = command.trim();
    trimmed.starts_with('"') && has_minimized_arg(trimmed)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Repair {
    /// Start with system is off, or the command already launches this exe.
    Leave,
    /// The Run value exists and points somewhere else (or is unquoted / missing `--minimized`).
    Rewrite,
}

/// Decide whether a registered command needs rewriting. `None` means the Run
/// value is absent: the setting is off, and repair must not create an entry.
/// StartupApproved is not an input: a Task Manager disable still leaves the
/// Run value in place, and rewriting that command must not flip the flag.
pub fn repair_decision(registered: Option<&str>, current_exe: &str) -> Repair {
    match registered {
        None => Repair::Leave,
        Some(command) if command.trim().is_empty() => Repair::Leave,
        Some(command) if command_matches_exe(command, current_exe) => Repair::Leave,
        Some(_) => Repair::Rewrite,
    }
}

/// Task Manager stores a 12-byte flag. The last eight bytes are a FILETIME;
/// they are zero while the entry is enabled. A missing value means enabled.
pub fn startup_approved_enabled(flag: Option<&[u8]>) -> bool {
    match flag {
        None => true,
        Some(bytes) if bytes.len() < 8 => true,
        Some(bytes) => bytes[bytes.len() - 8..].iter().all(|&b| b == 0),
    }
}

fn has_minimized_arg(command: &str) -> bool {
    command
        .split_whitespace()
        .any(|part| part.trim_matches('"') == MINIMIZED_ARG)
}

fn normalize_win_path(path: &str) -> String {
    let mut s = strip_verbatim_prefix(path.trim().trim_matches('"')).replace('/', "\\");
    while s.len() > 3 && s.ends_with('\\') {
        s.pop();
    }
    s.to_lowercase()
}

fn product_name() -> &'static str {
    static NAME: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    NAME.get_or_init(|| {
        let conf: serde_json::Value =
            serde_json::from_str(include_str!("../tauri.conf.json")).expect("tauri.conf.json");
        conf["productName"]
            .as_str()
            .expect("productName")
            .to_string()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const LOCAL: &str = r"C:\Users\sam\AppData\Local\YarmiplayServerTV\yarmiplayservertv.exe";
    const PROGRAM_FILES: &str = r"C:\Program Files\YarmiplayServerTV\yarmiplayservertv.exe";

    /// The plugin names its login entry after the product name; snapd only
    /// starts it if snapcraft.yaml declares that file name.
    #[test]
    fn snap_autostart_matches_the_plugin_entry() {
        let conf: serde_json::Value =
            serde_json::from_str(include_str!("../tauri.conf.json")).unwrap();
        let entry = format!("{}.desktop", conf["productName"].as_str().unwrap());
        let snapcraft = include_str!("../../snap/snapcraft.yaml");
        let declared: Vec<&str> = snapcraft
            .lines()
            .filter_map(|l| l.trim().strip_prefix("autostart:"))
            .map(str::trim)
            .collect();
        assert_eq!(declared, [entry.as_str()]);
    }

    #[test]
    fn launch_command_quotes_the_exe_and_passes_minimized() {
        assert_eq!(launch_command(LOCAL), format!("\"{LOCAL}\" --minimized"));
        assert_eq!(
            launch_command(
                r"\\?\C:\Users\sam\AppData\Local\YarmiplayServerTV\yarmiplayservertv.exe"
            ),
            format!("\"{LOCAL}\" --minimized")
        );
    }

    #[test]
    fn registered_exe_reads_quoted_and_unquoted_program_files_paths() {
        assert_eq!(
            registered_exe(&format!("\"{PROGRAM_FILES}\" --minimized")).as_deref(),
            Some(PROGRAM_FILES)
        );
        // The stale command seen on a real PC: unquoted, Program Files, --minimized.
        assert_eq!(
            registered_exe(&format!("{PROGRAM_FILES} --minimized")).as_deref(),
            Some(PROGRAM_FILES)
        );
        assert_eq!(registered_exe(""), None);
        assert_eq!(registered_exe("   "), None);
    }

    #[test]
    fn paths_equivalent_ignores_case_slash_and_verbatim_prefix() {
        assert!(paths_equivalent(
            r"C:\Users\sam\AppData\Local\YarmiplayServerTV\yarmiplayservertv.exe",
            r"c:/users/sam/appdata/local/yarmiplayservertv/yarmiplayservertv.exe"
        ));
        assert!(paths_equivalent(
            r"\\?\C:\Users\sam\AppData\Local\YarmiplayServerTV\yarmiplayservertv.exe",
            LOCAL
        ));
        assert!(!paths_equivalent(PROGRAM_FILES, LOCAL));
    }

    #[test]
    fn repair_rewrites_a_stale_or_unquoted_command_and_leaves_an_absent_one() {
        let current = launch_command(LOCAL);
        assert_eq!(repair_decision(None, LOCAL), Repair::Leave);
        assert_eq!(repair_decision(Some(""), LOCAL), Repair::Leave);
        assert_eq!(repair_decision(Some(&current), LOCAL), Repair::Leave);
        // Same folder, different casing: still this install.
        assert_eq!(
            repair_decision(
                Some(
                    r#""c:\users\sam\appdata\local\yarmiplayservertv\yarmiplayservertv.exe" --minimized"#
                ),
                LOCAL
            ),
            Repair::Leave
        );
        // Older per-machine path, missing file after the NSIS move.
        assert_eq!(
            repair_decision(Some(&format!("{PROGRAM_FILES} --minimized")), LOCAL),
            Repair::Rewrite
        );
        assert_eq!(
            repair_decision(Some(&format!("\"{PROGRAM_FILES}\" --minimized")), LOCAL),
            Repair::Rewrite
        );
        // Right exe, but the plugin's unquoted form, or no --minimized.
        assert_eq!(
            repair_decision(Some(&format!("{LOCAL} --minimized")), LOCAL),
            Repair::Rewrite
        );
        assert_eq!(
            repair_decision(Some(&format!("\"{LOCAL}\"")), LOCAL),
            Repair::Rewrite
        );
    }

    #[test]
    fn startup_approved_treats_a_missing_or_enabled_flag_as_on() {
        assert!(startup_approved_enabled(None));
        assert!(startup_approved_enabled(Some(&[
            0x02, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0
        ])));
        // Task Manager disable: leading 03 and a non-zero FILETIME.
        assert!(!startup_approved_enabled(Some(&[
            0x03, 0, 0, 0, 1, 2, 3, 4, 5, 6, 7, 8
        ])));
    }

    #[test]
    fn run_value_name_is_the_product_name() {
        let conf: serde_json::Value =
            serde_json::from_str(include_str!("../tauri.conf.json")).unwrap();
        assert_eq!(product_name(), conf["productName"].as_str().unwrap());
    }

    #[test]
    fn nsis_hooks_refresh_an_existing_entry_and_remove_it_on_uninstall() {
        let hooks = include_str!("../windows/hooks.nsh");
        assert!(hooks.contains("NSIS_HOOK_POSTINSTALL"));
        assert!(hooks.contains("YarmiRefreshAutostart"));
        assert!(hooks.contains("--minimized"));
        assert!(hooks.contains("NSIS_HOOK_POSTUNINSTALL"));
        assert!(hooks.contains("YarmiRemoveAutostart"));
        // NSIS rejects a normal Call from the uninstall section.
        assert!(hooks.contains("Call un.YarmiRemoveAutostart"));
        assert!(hooks.contains("Function un.YarmiRemoveAutostart"));
        assert!(hooks.contains(r"Software\Microsoft\Windows\CurrentVersion\Run"));
        // Refresh must not create a value that was not already there.
        assert!(hooks.contains("ReadRegStr"));
        // An updater uninstall pass must not drop the entry.
        assert!(hooks.contains("$UpdateMode"));
    }

    #[test]
    fn msi_fragment_removes_the_run_value_on_uninstall_but_not_upgrade() {
        let wxs = include_str!("../windows/autostart.wxs");
        let conf: serde_json::Value =
            serde_json::from_str(include_str!("../tauri.conf.json")).unwrap();
        let name = conf["productName"].as_str().unwrap();
        assert!(wxs.contains(name));
        assert!(wxs.contains(r"CurrentVersion\Run"));
        assert!(wxs.contains("NOT UPGRADINGPRODUCTCODE"));
        assert!(wxs.contains("REMOVE=\"ALL\""));
    }
}

#[cfg(windows)]
mod windows_run {
    use super::{launch_command, product_name, repair_decision, startup_approved_enabled, Repair};
    use std::ffi::OsStr;
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Foundation::{ERROR_FILE_NOT_FOUND, ERROR_MORE_DATA, ERROR_SUCCESS};
    use windows_sys::Win32::System::Registry::{
        RegDeleteKeyValueW, RegGetValueW, RegSetKeyValueW, HKEY, HKEY_CURRENT_USER,
        HKEY_LOCAL_MACHINE, REG_SZ, RRF_RT_REG_BINARY, RRF_RT_REG_SZ,
    };

    const RUN_KEY: &str = r"SOFTWARE\Microsoft\Windows\CurrentVersion\Run";
    const APPROVED_KEY: &str =
        r"SOFTWARE\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run";
    /// Same enabled blob auto-launch writes: 02 followed by a zero FILETIME.
    const APPROVED_ENABLED: [u8; 12] = [0x02, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0];

    pub fn is_enabled() -> bool {
        let Some((_, _)) = registered_command() else {
            return false;
        };
        startup_approved_enabled(approved_flag().as_deref())
    }

    pub fn set(enabled: bool) -> Result<(), String> {
        if enabled {
            let command = current_command()?;
            write_sz(HKEY_CURRENT_USER, RUN_KEY, product_name(), &command)?;
            write_bin(
                HKEY_CURRENT_USER,
                APPROVED_KEY,
                product_name(),
                &APPROVED_ENABLED,
            )?;
            // A leftover machine-wide value from an elevated run would start a
            // second copy, possibly from the old folder. Drop it when we can.
            let _ = delete_value(HKEY_LOCAL_MACHINE, RUN_KEY, product_name());
            let _ = delete_value(HKEY_LOCAL_MACHINE, APPROVED_KEY, product_name());
        } else {
            delete_value(HKEY_CURRENT_USER, RUN_KEY, product_name())?;
            let _ = delete_value(HKEY_CURRENT_USER, APPROVED_KEY, product_name());
            let _ = delete_value(HKEY_LOCAL_MACHINE, RUN_KEY, product_name());
            let _ = delete_value(HKEY_LOCAL_MACHINE, APPROVED_KEY, product_name());
        }
        Ok(())
    }

    pub fn heal() -> Result<(), String> {
        let exe = current_exe_string()?;
        for root in [HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE] {
            let Some(command) = read_sz(root, RUN_KEY, product_name()) else {
                continue;
            };
            if repair_decision(Some(&command), &exe) == Repair::Rewrite {
                let write = write_sz(root, RUN_KEY, product_name(), &launch_command(&exe));
                if root == HKEY_CURRENT_USER {
                    write?;
                }
            }
        }
        Ok(())
    }

    fn current_command() -> Result<String, String> {
        Ok(launch_command(&current_exe_string()?))
    }

    fn current_exe_string() -> Result<String, String> {
        let exe = std::env::current_exe().map_err(|e| format!("current exe: {e}"))?;
        Ok(exe.to_string_lossy().into_owned())
    }

    fn registered_command() -> Option<(HKEY, String)> {
        if let Some(command) = read_sz(HKEY_CURRENT_USER, RUN_KEY, product_name()) {
            return Some((HKEY_CURRENT_USER, command));
        }
        read_sz(HKEY_LOCAL_MACHINE, RUN_KEY, product_name()).map(|c| (HKEY_LOCAL_MACHINE, c))
    }

    fn approved_flag() -> Option<Vec<u8>> {
        let (root, _) = registered_command()?;
        read_bin(root, APPROVED_KEY, product_name())
    }

    fn wide(s: &str) -> Vec<u16> {
        OsStr::new(s)
            .encode_wide()
            .chain(std::iter::once(0))
            .collect()
    }

    fn read_sz(root: HKEY, subkey: &str, name: &str) -> Option<String> {
        let sub = wide(subkey);
        let value = wide(name);
        let mut bytes = 0u32;
        let probe = unsafe {
            RegGetValueW(
                root,
                sub.as_ptr(),
                value.as_ptr(),
                RRF_RT_REG_SZ,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                &mut bytes,
            )
        };
        if probe == ERROR_FILE_NOT_FOUND || bytes < 2 {
            return None;
        }
        if probe != ERROR_SUCCESS && probe != ERROR_MORE_DATA {
            return None;
        }
        let mut buf = vec![0u16; (bytes as usize).div_ceil(2)];
        let mut buf_bytes = (buf.len() * 2) as u32;
        let status = unsafe {
            RegGetValueW(
                root,
                sub.as_ptr(),
                value.as_ptr(),
                RRF_RT_REG_SZ,
                std::ptr::null_mut(),
                buf.as_mut_ptr().cast(),
                &mut buf_bytes,
            )
        };
        if status != ERROR_SUCCESS {
            return None;
        }
        let len = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
        Some(String::from_utf16_lossy(&buf[..len]))
    }

    fn read_bin(root: HKEY, subkey: &str, name: &str) -> Option<Vec<u8>> {
        let sub = wide(subkey);
        let value = wide(name);
        let mut bytes = 0u32;
        let probe = unsafe {
            RegGetValueW(
                root,
                sub.as_ptr(),
                value.as_ptr(),
                RRF_RT_REG_BINARY,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                &mut bytes,
            )
        };
        if probe == ERROR_FILE_NOT_FOUND || bytes == 0 {
            return None;
        }
        if probe != ERROR_SUCCESS && probe != ERROR_MORE_DATA {
            return None;
        }
        let mut buf = vec![0u8; bytes as usize];
        let mut buf_bytes = bytes;
        let status = unsafe {
            RegGetValueW(
                root,
                sub.as_ptr(),
                value.as_ptr(),
                RRF_RT_REG_BINARY,
                std::ptr::null_mut(),
                buf.as_mut_ptr().cast(),
                &mut buf_bytes,
            )
        };
        if status != ERROR_SUCCESS {
            return None;
        }
        buf.truncate(buf_bytes as usize);
        Some(buf)
    }

    fn write_sz(root: HKEY, subkey: &str, name: &str, data: &str) -> Result<(), String> {
        let sub = wide(subkey);
        let value = wide(name);
        let payload = wide(data);
        let status = unsafe {
            RegSetKeyValueW(
                root,
                sub.as_ptr(),
                value.as_ptr(),
                REG_SZ,
                payload.as_ptr().cast(),
                (payload.len() * 2) as u32,
            )
        };
        if status == ERROR_SUCCESS {
            Ok(())
        } else {
            Err(format!("registry write failed ({status})"))
        }
    }

    fn write_bin(root: HKEY, subkey: &str, name: &str, data: &[u8]) -> Result<(), String> {
        let sub = wide(subkey);
        let value = wide(name);
        let status = unsafe {
            RegSetKeyValueW(
                root,
                sub.as_ptr(),
                value.as_ptr(),
                windows_sys::Win32::System::Registry::REG_BINARY,
                data.as_ptr().cast(),
                data.len() as u32,
            )
        };
        if status == ERROR_SUCCESS {
            Ok(())
        } else {
            Err(format!("registry write failed ({status})"))
        }
    }

    fn delete_value(root: HKEY, subkey: &str, name: &str) -> Result<(), String> {
        let sub = wide(subkey);
        let value = wide(name);
        let status = unsafe { RegDeleteKeyValueW(root, sub.as_ptr(), value.as_ptr()) };
        if status == ERROR_SUCCESS || status == ERROR_FILE_NOT_FOUND {
            Ok(())
        } else {
            Err(format!("registry delete failed ({status})"))
        }
    }
}

#[cfg(windows)]
mod startup_task {
    use windows::core::HSTRING;
    use windows::ApplicationModel::Activation::ActivationKind;
    use windows::ApplicationModel::{AppInstance, StartupTask, StartupTaskState};

    /// The TaskId in AppxManifest.xml.
    const TASK_ID: &str = "YarmiplayServerTV";

    fn task() -> windows::core::Result<StartupTask> {
        StartupTask::GetAsync(&HSTRING::from(TASK_ID))?.join()
    }

    pub fn is_enabled() -> bool {
        task()
            .and_then(|t| t.State())
            .map(|s| s == StartupTaskState::Enabled || s == StartupTaskState::EnabledByPolicy)
            .unwrap_or(false)
    }

    pub fn set(enabled: bool) -> Result<bool, String> {
        let task = task().map_err(|e| format!("startup task: {e}"))?;
        if enabled {
            let state = task
                .RequestEnableAsync()
                .and_then(|op| op.join())
                .map_err(|e| format!("startup task: {e}"))?;
            if state == StartupTaskState::DisabledByUser {
                return Err("Start with system was switched off in Task Manager. Switch YarmiplayServerTV on under Startup apps there".into());
            }
            if state == StartupTaskState::DisabledByPolicy {
                return Err(
                    "Start with system is switched off by your organization's policy".into(),
                );
            }
        } else {
            task.Disable().map_err(|e| format!("startup task: {e}"))?;
        }
        Ok(is_enabled())
    }

    pub fn activated() -> bool {
        AppInstance::GetActivatedEventArgs()
            .and_then(|args| args.Kind())
            .map(|kind| kind == ActivationKind::StartupTask)
            .unwrap_or(false)
    }
}
