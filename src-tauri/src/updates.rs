//! Updates from the latest GitHub release. The release workflow publishes
//! `latest.json` with installers signed by the updater key; the public half is
//! in tauri.conf.json, and the plugin refuses anything it didn't sign.
//!
//! Nothing contacts GitHub unless the user clicks "Check for updates" or
//! turns on automatic updates (`updates.auto`). Then checks run about a
//! minute after startup and again on the saved schedule (30 minutes unless
//! the user picked another), a found update is downloaded right away, and it
//! installs when nobody is using Syncplay and the install needs no
//! administrator prompt; .msi and .deb installs wait for a click instead,
//! since an unanswered prompt would leave the servers down.
//!
//! From 2.0.0 a Windows update is the NSIS setup (`windows-x86_64` in
//! latest.json), even when this copy was installed from the transitional
//! MSI. 1.9.x still downloads `windows-x86_64-msi` with its own updater.
//! The setup removes that MSI (one UAC prompt) and keeps AppData.

use crate::orchestrator::App;
use crate::tls::Notify;
use parking_lot::{Mutex, RwLock};
use serde::Serialize;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tauri::utils::config::BundleType;
use tauri::{AppHandle, Manager};
use tauri_plugin_updater::{Update, UpdaterExt};
use tracing::{info, warn};

pub(crate) const FIRST_CHECK: Duration = Duration::from_secs(60);
/// How often a downloaded update retries installing while Syncplay is busy.
const INSTALL_RETRY: Duration = Duration::from_secs(10 * 60);

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateStatus {
    /// "idle", "checking", "upToDate", "downloading", "ready", "installing" or "error".
    pub phase: &'static str,
    /// The newer version, once one is found.
    pub version: Option<String>,
    pub notes: Option<String>,
    pub downloaded: u64,
    pub total: Option<u64>,
    pub error: Option<String>,
    /// Unix seconds.
    pub last_check: Option<i64>,
    /// Whether this kind of install can update without an administrator prompt.
    pub unattended: bool,
    /// False in development builds and copies a store or package manager updates.
    pub supported: bool,
    /// Who updates this copy instead: "microsoft-store", "snap", or a distribution's name.
    pub managed_by: Option<String>,
}

pub struct Updates {
    status: RwLock<UpdateStatus>,
    ready: Mutex<Option<(Update, Arc<Vec<u8>>)>>,
    busy: tokio::sync::Mutex<()>,
    /// Set by the Windows exit hook once it has stopped the services.
    services_stopped: AtomicBool,
    notify: Notify,
    /// Wakes the update-check loop when the interval changes.
    schedule: tokio::sync::Notify,
    /// Wakes the Jellyfin library refresh, which shares that interval.
    /// A separate `Notify` so one `notify_one` cannot leave the other loop asleep.
    library_schedule: tokio::sync::Notify,
}

impl Updates {
    pub fn new(notify: Notify) -> Arc<Self> {
        Arc::new(Self {
            status: RwLock::new(UpdateStatus {
                phase: "idle",
                version: None,
                notes: None,
                downloaded: 0,
                total: None,
                error: None,
                last_check: None,
                unattended: unattended(),
                supported: supported(),
                managed_by: crate::paths::managed_by().map(str::to_string),
            }),
            ready: Mutex::new(None),
            busy: tokio::sync::Mutex::new(()),
            services_stopped: AtomicBool::new(false),
            notify,
            schedule: tokio::sync::Notify::new(),
            library_schedule: tokio::sync::Notify::new(),
        })
    }

    /// The control panel saved a new check interval. Update checks and the
    /// Jellyfin library refresh both wait on this.
    pub fn schedule_changed(&self) {
        self.schedule.notify_one();
        self.library_schedule.notify_one();
    }

    /// Wakes when [`Self::schedule_changed`] runs, so a new interval applies live.
    pub fn library_schedule_listener(&self) -> tokio::sync::futures::Notified<'_> {
        self.library_schedule.notified()
    }

    pub fn status(&self) -> UpdateStatus {
        self.status.read().clone()
    }

    fn set(&self, f: impl FnOnce(&mut UpdateStatus)) {
        f(&mut self.status.write());
        (self.notify)();
    }
}

/// This branch is a side-by-side test build. It must not replace itself with
/// the live GitHub release (currently older than 2.3.0) or nag about updates.
pub const TEST_BUILD: bool = true;

/// Store and package-manager copies mustn't update themselves around their store.
pub fn supported() -> bool {
    !TEST_BUILD && !tauri::is_dev() && crate::paths::managed_by().is_none()
}

fn managed_error() -> Option<String> {
    crate::paths::managed_by().map(|m| format!("This copy is updated by {}", updater_name(m)))
}

fn updater_name(managed_by: &str) -> &'static str {
    match managed_by {
        "microsoft-store" => "the Microsoft Store",
        "snap" => "the Snap Store",
        _ => "your package manager",
    }
}

fn unattended() -> bool {
    !matches!(
        tauri::utils::platform::bundle_type(),
        Some(BundleType::Msi | BundleType::Deb | BundleType::Rpm)
    )
}

fn unix_now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

/// Scheduled checks while automatic updates are on; nothing runs in
/// development builds or the Store package.
pub fn start(handle: AppHandle) {
    if !supported() {
        return;
    }
    tauri::async_runtime::spawn(async move {
        let schedule = handle.state::<Arc<App>>().updates.clone();
        let mut last_check: Option<Instant> = None;
        let mut started = false;
        loop {
            let updates = handle.state::<Arc<App>>().settings().updates;
            let interval = updates.interval();
            let wait = if !started {
                FIRST_CHECK
            } else if updates.auto {
                let until = last_check
                    .map(|t| interval.saturating_sub(t.elapsed()))
                    .unwrap_or(Duration::ZERO);
                until.min(INSTALL_RETRY).max(Duration::from_secs(1))
            } else {
                INSTALL_RETRY
            };
            tokio::select! {
                _ = tokio::time::sleep(wait) => {}
                _ = schedule.schedule.notified() => {}
            }
            started = true;
            let updates = handle.state::<Arc<App>>().settings().updates;
            if check_is_due(
                updates.auto,
                last_check.map(|t| t.elapsed()),
                updates.interval(),
            ) {
                last_check = Some(Instant::now());
                let _ = check(&handle).await;
            }
            if updates.auto {
                auto_install(&handle).await;
            }
        }
    });
}

/// Whether an automatic check should run. `since_last` is how long ago the
/// previous check finished; `None` means there has not been one yet.
pub fn check_is_due(auto: bool, since_last: Option<Duration>, interval: Duration) -> bool {
    auto && since_last.is_none_or(|elapsed| elapsed >= interval)
}

/// Jellyfin library refresh uses the same interval as update checks, including
/// when automatic updates are off. `None` means the first refresh is due.
pub fn library_refresh_is_due(since_last: Option<Duration>, interval: Duration) -> bool {
    since_last.is_none_or(|elapsed| elapsed >= interval)
}

/// Called when the user turns automatic updates on, so they needn't wait
/// for the next scheduled round.
pub fn turned_on(handle: &AppHandle) {
    if !supported() {
        return;
    }
    let handle = handle.clone();
    tauri::async_runtime::spawn(async move {
        if check(&handle).await.is_ok() {
            auto_install(&handle).await;
        }
    });
}

async fn auto_install(handle: &AppHandle) {
    let app = handle.state::<Arc<App>>().inner().clone();
    let snap = app.snapshot();
    let ready = app.updates.ready.lock().is_some();
    if ready && snap.update.unattended {
        if snap.syncplay.users > 0 {
            info!("update ready; waiting until nobody is using Syncplay");
            return;
        }
        let _ = install(handle).await;
    }
}

/// Look for a newer release and download it. Errors also land in the status.
pub async fn check(handle: &AppHandle) -> Result<(), String> {
    if let Some(e) = managed_error() {
        return Err(e);
    }
    let app = handle.state::<Arc<App>>().inner().clone();
    let updates = app.updates.clone();
    let Ok(_busy) = updates.busy.try_lock() else {
        return Err("An update is already being checked or installed".into());
    };
    if updates.ready.lock().is_some() {
        return Ok(());
    }
    updates.set(|s| {
        s.phase = "checking";
        s.error = None;
    });

    let shutdown_app = app.clone();
    let found = async {
        let builder = handle.updater_builder();
        // The NSIS setup is the Windows package from here on. An MSI-bundle
        // copy of 2.0.0 still updates, and the setup uninstalls that MSI.
        #[cfg(windows)]
        let builder = builder.target("windows-x86_64");
        builder
            // Windows: the plugin starts the installer, then exits the process.
            .on_before_exit(move || {
                tauri::async_runtime::block_on(shutdown_app.shutdown());
                shutdown_app
                    .updates
                    .services_stopped
                    .store(true, Ordering::SeqCst);
            })
            .build()
            .map_err(|e| e.to_string())?
            .check()
            .await
            .map_err(|e| e.to_string())
    }
    .await;
    let now = unix_now();
    let update = match found {
        Ok(Some(update)) => update,
        Ok(None) => {
            updates.set(|s| {
                s.phase = "upToDate";
                s.version = None;
                s.notes = None;
                s.last_check = Some(now);
            });
            return Ok(());
        }
        Err(e) => {
            warn!(error = %e, "update check failed");
            updates.set(|s| {
                s.phase = "error";
                s.error = Some(format!("Could not check for updates: {e}"));
                s.last_check = Some(now);
            });
            return Err(e);
        }
    };

    info!(version = %update.version, "update available, downloading");
    updates.set(|s| {
        s.phase = "downloading";
        s.version = Some(update.version.clone());
        s.notes = update.body.clone();
        s.downloaded = 0;
        s.total = None;
        s.last_check = Some(now);
    });
    let progress = updates.clone();
    let bytes = update
        .download(
            move |chunk, total| {
                progress.set(|s| {
                    s.downloaded += chunk as u64;
                    s.total = total;
                })
            },
            || {},
        )
        .await;
    match bytes {
        Ok(bytes) => {
            info!(version = %update.version, "update downloaded and verified");
            *updates.ready.lock() = Some((update, Arc::new(bytes)));
            updates.set(|s| s.phase = "ready");
            Ok(())
        }
        Err(e) => {
            warn!(error = %e, "update download failed");
            let e = e.to_string();
            updates.set(|s| {
                s.phase = "error";
                s.error = Some(format!("Could not download the update: {e}"));
            });
            Err(e)
        }
    }
}

/// Install the downloaded update and restart into it.
pub async fn install(handle: &AppHandle) -> Result<(), String> {
    if tauri::is_dev() {
        return Err("Updates can't be installed over a development build".into());
    }
    if let Some(e) = managed_error() {
        return Err(e);
    }
    let app = handle.state::<Arc<App>>().inner().clone();
    let updates = app.updates.clone();
    let Ok(_busy) = updates.busy.try_lock() else {
        return Err("An update is already being checked or installed".into());
    };
    let Some((update, bytes)) = updates.ready.lock().clone() else {
        return Err("No update is ready to install".into());
    };
    info!(version = %update.version, "installing update");
    updates.set(|s| {
        s.phase = "installing";
        s.error = None;
    });

    let result = tokio::task::spawn_blocking(move || update.install(&*bytes))
        .await
        .map_err(|e| e.to_string())
        .and_then(|r| r.map_err(|e| e.to_string()));

    match result {
        Ok(()) => {
            crate::request_restart(handle);
            Ok(())
        }
        Err(e) => {
            warn!(error = %e, "update install failed");
            if updates.services_stopped.load(Ordering::SeqCst) {
                // The services are already down; start over cleanly.
                crate::request_restart(handle);
            }
            updates.set(|s| {
                s.phase = "ready";
                s.error = Some(format!("Could not install the update: {e}"));
            });
            Err(e)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{check_is_due, library_refresh_is_due, updater_name};
    use std::time::Duration;

    #[test]
    fn windows_installer_hook_leaves_the_old_msi_and_settings() {
        let text = include_str!("../windows/hooks.nsh");
        assert!(!text.contains("6F3E2B1C-8D4A-4F7E-9B2C-5A1D3E7F9C42"));
        assert!(!text.contains("msiexec.exe /x"));
        assert!(!text.contains("YarmiRemoveMsi"));
        assert!(text.contains("installer-progress.bmp"));
        assert!(text.contains("comfyplay-installer-progress.bmp"));
        assert!(!text.contains("#101426") && !text.contains("#B98BE6"));
        let banner = include_str!("../windows/installer-progress.svg");
        assert!(banner.contains("Installing Comfyplay Server"));
        let lower = text.to_ascii_lowercase();
        assert!(!lower.contains("rmdir") && !lower.contains("delete \"$appdata"));
    }

    #[test]
    fn test_build_does_not_offer_updates() {
        assert!(super::TEST_BUILD);
        assert!(!super::supported());
    }

    #[test]
    fn windows_app_manifest_runs_as_invoker() {
        let text = include_str!("../windows/app.manifest");
        assert!(text.contains("Microsoft.Windows.Common-Controls"));
        assert!(text.contains(r#"requestedExecutionLevel level="asInvoker""#));
        assert!(!text.contains("requireAdministrator"));
        assert!(!text.contains("highestAvailable"));
    }

    #[test]
    fn the_schedule_follows_the_saved_interval() {
        let half_hour = Duration::from_secs(30 * 60);
        let quarter = Duration::from_secs(15 * 60);
        let day = Duration::from_secs(24 * 60 * 60);
        assert!(!check_is_due(false, None, half_hour));
        assert!(
            check_is_due(true, None, half_hour),
            "the first check is due"
        );
        assert!(!check_is_due(
            true,
            Some(Duration::from_secs(29 * 60)),
            half_hour
        ));
        assert!(check_is_due(true, Some(half_hour), half_hour));
        assert!(check_is_due(true, Some(quarter), quarter));
        assert!(!check_is_due(true, Some(quarter), day));
        assert!(
            library_refresh_is_due(None, half_hour),
            "the first library refresh is due even when automatic updates are off"
        );
        assert!(!library_refresh_is_due(
            Some(Duration::from_secs(29 * 60)),
            half_hour
        ));
        assert!(library_refresh_is_due(Some(half_hour), half_hour));
        assert!(library_refresh_is_due(Some(quarter), quarter));
        assert!(
            check_is_due(true, Some(Duration::from_secs(12 * 60 * 60)), quarter),
            "shortening the interval makes the next check due without a restart"
        );
    }

    #[test]
    fn names_who_updates_the_copy() {
        assert_eq!(updater_name("microsoft-store"), "the Microsoft Store");
        assert_eq!(updater_name("snap"), "the Snap Store");
        assert_eq!(updater_name("debian"), "your package manager");
        assert_eq!(updater_name("package-manager"), "your package manager");
    }
}
