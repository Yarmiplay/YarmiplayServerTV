//! "Start with system". The autostart plugin's login entry (the HKCU Run key
//! on Windows) never reaches Windows from the Microsoft Store package, so that
//! copy switches the startup task declared in src-tauri/msix/AppxManifest.xml
//! instead. The Snap keeps the plugin's entry: its autostart folder is inside
//! the snap's home, where snapd looks for the `autostart` file named in
//! snap/snapcraft.yaml. The Windows calls block briefly; keep them off the
//! main thread.

use tauri::AppHandle;
use tauri_plugin_autostart::ManagerExt as _;

pub fn is_enabled(app: &AppHandle) -> bool {
    #[cfg(windows)]
    if crate::paths::package_family().is_some() {
        return startup_task::is_enabled();
    }
    app.autolaunch().is_enabled().unwrap_or(false)
}

/// Returns whether it is on afterwards.
pub fn set(app: &AppHandle, enabled: bool) -> Result<bool, String> {
    #[cfg(windows)]
    if crate::paths::package_family().is_some() {
        return startup_task::set(enabled);
    }
    let launcher = app.autolaunch();
    let result = if enabled {
        launcher.enable()
    } else {
        launcher.disable()
    };
    result.map_err(|e| e.to_string())?;
    Ok(launcher.is_enabled().unwrap_or(false))
}

/// Whether this run was started at login: the plugin's entry passes
/// `--minimized`, the startup task shows up as the activation kind.
pub fn launched_at_login() -> bool {
    if std::env::args().any(|a| a == "--minimized") {
        return true;
    }
    #[cfg(windows)]
    if crate::paths::package_family().is_some() {
        return startup_task::activated();
    }
    false
}

#[cfg(test)]
mod tests {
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
        assert_eq!(entry, "Comfyplay Server.desktop");
    }

    /// Side-by-side with YarmiplayServerTV: different product, identifier,
    /// binary and MSI upgrade code, and the NSIS hooks must not uninstall it.
    #[test]
    fn test_build_installs_beside_yarmiplay_servertv() {
        let conf: serde_json::Value =
            serde_json::from_str(include_str!("../tauri.conf.json")).unwrap();
        assert_eq!(conf["productName"], "Comfyplay Server");
        assert_eq!(conf["identifier"], "com.comfyplay.server");
        assert_eq!(conf["mainBinaryName"], "comfyplayserver");
        assert_eq!(
            conf["bundle"]["windows"]["wix"]["upgradeCode"],
            "ce665e25-f476-466a-8a08-e78320ba60fe"
        );
        assert_ne!(
            conf["bundle"]["windows"]["wix"]["upgradeCode"],
            "6f3e2b1c-8d4a-4f7e-9b2c-5a1d3e7f9c42"
        );
        let hooks = include_str!("../windows/hooks.nsh");
        assert!(hooks.contains("Installing Comfyplay Server..."));
        assert!(!hooks.contains("YarmiRemoveMsi"));
        assert!(!hooks.contains("6F3E2B1C-8D4A-4F7E-9B2C-5A1D3E7F9C42"));
        assert!(crate::updates::TEST_BUILD);
        assert!(!crate::updates::supported() || tauri::is_dev());
        assert!(!hooks.to_ascii_lowercase().contains("currentversion\\run"));
        // The autostart plugin names the Windows Run value after productName.
        assert_ne!(conf["productName"], "YarmiplayServerTV");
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
                return Err("Start with system was switched off in Task Manager. Switch Comfyplay Server on under Startup apps there".into());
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
