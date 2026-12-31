//! User settings, stored as JSON in the OS config folder. Secrets (DuckDNS
//! token, Jellyfin and Plex access tokens) are not here; see [`crate::secrets`].

use crate::paths::{load_durable, write_atomic};
use serde::{Deserialize, Serialize};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};

/// False after a damaged settings file could not be recovered; saves are skipped.
static SETTINGS_PERSIST: AtomicBool = AtomicBool::new(true);

pub fn settings_may_persist() -> bool {
    SETTINGS_PERSIST.load(Ordering::SeqCst)
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
#[serde(default, rename_all = "camelCase")]
pub struct Settings {
    pub syncplay: SyncplaySettings,
    pub jellyfin: JellyfinSettings,
    pub plex: PlexSettings,
    pub tls: TlsSettings,
    pub browser: BrowserSettings,
    pub updates: UpdateSettings,
    pub ui: UiSettings,
}

/// Control-panel colours. Lilac is the default; Classic keeps the previous blue look.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default, rename_all = "camelCase")]
pub struct UiSettings {
    pub theme: String,
}

impl Default for UiSettings {
    fn default() -> Self {
        Self {
            theme: default_theme(),
        }
    }
}

pub fn default_theme() -> String {
    "lilac".into()
}

pub fn normalize_theme(theme: &str) -> String {
    match theme {
        "classic" | "blue" => "classic".into(),
        // "noire" is the app's previous name for this palette.
        "lilac" | "noire" => "lilac".into(),
        _ => default_theme(),
    }
}

/// Minutes between automatic update checks. The control panel offers these.
pub const UPDATE_INTERVALS: [u32; 7] = [15, 30, 60, 120, 360, 720, 1440];

/// Checks that never saved an interval stay on the previous built-in schedule.
pub fn default_update_interval() -> u32 {
    30
}

/// Unknown values (including a missing field that deserialized as 0) become 30 minutes.
pub fn normalize_update_interval(minutes: u32) -> u32 {
    if UPDATE_INTERVALS.contains(&minutes) {
        minutes
    } else {
        default_update_interval()
    }
}

/// Updates from the latest GitHub release (see `crate::updates`).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default, rename_all = "camelCase")]
pub struct UpdateSettings {
    /// Check GitHub on a schedule, download what's new and install it when
    /// nobody is using Syncplay. Off until the user opts in.
    pub auto: bool,
    /// How often to check, in minutes. One of [`UPDATE_INTERVALS`].
    #[serde(default = "default_update_interval")]
    pub interval_minutes: u32,
}

impl Default for UpdateSettings {
    fn default() -> Self {
        Self {
            auto: false,
            interval_minutes: default_update_interval(),
        }
    }
}

impl UpdateSettings {
    pub fn interval(&self) -> std::time::Duration {
        std::time::Duration::from_secs(
            u64::from(normalize_update_interval(self.interval_minutes)) * 60,
        )
    }
}

/// Access to the control panel from a web browser on this PC (see `crate::web`).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default, rename_all = "camelCase")]
pub struct BrowserSettings {
    pub enabled: bool,
}

impl Default for BrowserSettings {
    fn default() -> Self {
        Self { enabled: true }
    }
}

/// Who may join the Syncplay server.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "lowercase")]
pub enum SyncplayAccess {
    #[default]
    Open,
    /// The password, for everyone; device keys aren't checked.
    #[serde(rename = "passwordOnly")]
    PasswordOnly,
    /// The password, or a device the host approved.
    Password,
    /// Only devices the host approved (YarmiplayTV).
    Approved,
}

impl SyncplayAccess {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Open => "open",
            Self::PasswordOnly => "passwordOnly",
            Self::Password => "password",
            Self::Approved => "approved",
        }
    }

    pub fn uses_password(self) -> bool {
        matches!(self, Self::PasswordOnly | Self::Password)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default, rename_all = "camelCase")]
pub struct SyncplaySettings {
    pub enabled: bool,
    pub port: u16,
    pub access: SyncplayAccess,
    /// Plain text; shown in the UI so it can be shared with friends. Used in
    /// the `passwordOnly` and `password` modes only.
    pub password: String,
    /// In `password` mode, a YarmiplayTV device that joins with the password
    /// is added to the approved list. On by default.
    pub auto_approve_password: bool,
    /// Welcome message, sent to clients as the Hello reply's `motd`.
    pub motd: String,
    pub isolate_rooms: bool,
    pub disable_chat: bool,
    pub disable_ready: bool,
    pub max_chat_message_length: u32,
    pub max_username_length: u32,
    pub upnp: bool,
    /// Behave exactly like the official server: no YarmiplayTV extensions,
    /// no file relay, no Jellyfin on the Syncplay port.
    pub vanilla_mode: bool,
    /// Let YarmiplayTV clients stream each other's files through this server.
    pub file_relay: bool,
    /// How room voice is offered. Built-in yv1 is the default.
    pub voice_provider: VoiceProvider,
    /// Optional Discord Application ID for room voice chat lobbies.
    /// Used only when `voice_provider` is Discord Application Lobbies and this is non-empty.
    pub discord_app_id: String,
    /// Relay voice between people in a Syncplay room, on the Syncplay port
    /// itself (no extra port). On by default; off in vanilla mode.
    /// `--voice` / `--no-voice` and `YARMIPLAYSERVERTV_VOICE` override this at startup.
    /// The Voice page, the tray item, and these flags all write this same field.
    pub voice: bool,
    /// Voice seats allowed in one room. New joins over this are refused immediately.
    pub voice_max_participants: u32,
    /// Opus target, bits per second, advertised to clients.
    pub voice_max_bitrate: u32,
    /// Drop a voice frame larger than this. The protocol ceiling is 1200.
    pub voice_max_packet_bytes: u32,
    /// Speaking indicators accepted from one seat per second.
    pub voice_activity_per_sec: u32,
    /// Log dropped voice frames. Delivery failures are always logged.
    pub voice_diagnostics: bool,
    /// Tell clients to send Opus in-band FEC.
    pub voice_fec: bool,
    /// Tell clients to send Opus DTX.
    pub voice_dtx: bool,
    /// Disk space the relay cache may use, in GB.
    pub relay_cache_gb: u32,
    /// Let Syncplay users create managed rooms, where only operators control playback.
    pub managed_rooms: bool,
    /// Origins of web pages allowed to join from a browser (`GET /yarmiplay/ws`)
    /// and to read the relay and MyAnimeList passthrough cross-origin.
    pub web_origins: Vec<String>,
}

impl SyncplaySettings {
    pub fn relay_effective(&self) -> bool {
        self.file_relay && !self.vanilla_mode
    }

    pub fn voice_effective(&self) -> bool {
        self.voice && !self.vanilla_mode
    }
}

impl Default for SyncplaySettings {
    fn default() -> Self {
        Self {
            enabled: false,
            port: 8999,
            access: SyncplayAccess::Open,
            password: String::new(),
            auto_approve_password: true,
            motd: String::new(),
            isolate_rooms: false,
            disable_chat: false,
            disable_ready: false,
            max_chat_message_length: 150,
            max_username_length: 150,
            upnp: false,
            vanilla_mode: false,
            file_relay: true,
            voice_provider: VoiceProvider::Yv1,
            discord_app_id: String::new(),
            voice: true,
            voice_max_participants: crate::syncplay::voice::MAX_SEATS as u32,
            voice_max_bitrate: crate::syncplay::voice::DEFAULT_BITRATE,
            voice_max_packet_bytes: crate::syncplay::voice::MAX_PACKET as u32,
            voice_activity_per_sec: crate::syncplay::voice::ACTIVITY_PER_SEC as u32,
            voice_diagnostics: true,
            voice_fec: true,
            voice_dtx: true,
            relay_cache_gb: 10,
            managed_rooms: true,
            web_origins: default_web_origins(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default, rename_all = "camelCase")]
pub struct JellyfinSettings {
    pub enabled: bool,
    pub http_port: u16,
    pub https_port: u16,
    pub upnp: bool,
    /// Set once the built-in first-run setup has completed.
    pub setup_complete: bool,
    pub admin_user: Option<String>,
    pub admin_user_id: Option<String>,
    /// Stable id this app uses when it talks to the Jellyfin API.
    pub device_id: String,
    /// Offer this Jellyfin to YarmiplayTV users on the Syncplay server, signed
    /// in as a hidden guest account.
    pub share_with_syncplay: bool,
    /// The guest account's Jellyfin user id; managed by the app.
    pub guest_user_id: Option<String>,
    /// Library folders whose loose episodes are sorted into show folders
    /// as they arrive.
    pub keep_sorted: Vec<String>,
    /// Optional PEM certificate for Jellyfin HTTPS. Empty chooses automatically.
    pub cert_path: String,
    /// Optional PEM private key for Jellyfin HTTPS. Empty chooses automatically.
    pub key_path: String,
}

impl Default for JellyfinSettings {
    fn default() -> Self {
        Self {
            enabled: false,
            http_port: 8096,
            https_port: 8920,
            upnp: false,
            setup_complete: false,
            admin_user: None,
            admin_user_id: None,
            device_id: String::new(),
            share_with_syncplay: false,
            guest_user_id: None,
            keep_sorted: Vec::new(),
            cert_path: String::new(),
            key_path: String::new(),
        }
    }
}

/// A Plex Media Server the user installed themselves. The app never installs,
/// starts or stops Plex; it watches it, manages libraries and shares it.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default, rename_all = "camelCase")]
pub struct PlexSettings {
    /// Watch and manage the local Plex.
    pub enabled: bool,
    /// The port Plex listens on (32400 unless the user changed it in Plex).
    pub port: u16,
    pub upnp: bool,
    /// Stable `X-Plex-Client-Identifier` this app uses with plex.tv and Plex.
    pub client_id: String,
    /// The plex.tv account linked in the app; managed by the app.
    pub account_user: Option<String>,
    /// The Plex server's machine identifier, once seen; managed by the app.
    pub machine_id: Option<String>,
    /// Invite YarmiplayTV users on the Syncplay server as Plex friends.
    pub share_with_syncplay: bool,
    /// Library section ids shared with them; None shares every library.
    pub shared_sections: Option<Vec<String>>,
    /// People this app invited; the host's own Plex friends are never listed
    /// or touched. Managed by the app.
    pub invited: Vec<PlexInvite>,
    /// Plex's `customConnections` before sharing set it, restored when
    /// sharing is switched off. Managed by the app.
    pub saved_custom_connections: Option<String>,
}

impl Default for PlexSettings {
    fn default() -> Self {
        Self {
            enabled: false,
            port: 32400,
            upnp: false,
            client_id: String::new(),
            account_user: None,
            machine_id: None,
            share_with_syncplay: false,
            shared_sections: None,
            invited: Vec::new(),
            saved_custom_connections: None,
        }
    }
}

/// A Plex friend invite made for a YarmiplayTV user on the Syncplay server.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
#[serde(default, rename_all = "camelCase")]
pub struct PlexInvite {
    /// The invitee's plex.tv user id.
    pub plex_user_id: String,
    pub username: String,
    /// Their Syncplay username when they asked.
    pub syncplay_name: String,
    /// plex.tv's id for the share, used to update or remove it.
    pub share_id: String,
    /// Unix seconds.
    pub at: u64,
}

impl Settings {
    /// Jellyfin sharing as configured; it still needs Jellyfin running and signed in.
    pub fn share_effective(&self) -> bool {
        self.jellyfin.share_with_syncplay && !self.syncplay.vanilla_mode
    }

    /// Plex sharing as configured; it still needs Plex running and a linked account.
    pub fn plex_share_effective(&self) -> bool {
        self.plex.enabled && self.plex.share_with_syncplay && !self.syncplay.vanilla_mode
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default, rename_all = "camelCase")]
pub struct TlsSettings {
    pub enabled: bool,
    /// Where the certificate's name comes from.
    pub provider: TlsProvider,
    /// `name` or `name.duckdns.org`.
    pub duckdns_domain: String,
    /// The user's own domain (`tv.example.com`), for `TlsProvider::Domain`.
    pub own_domain: String,
    pub email: String,
    pub staging: bool,
    /// Publish this PC's public IPv6 address on DuckDNS too.
    pub ipv6: bool,
    /// A second DuckDNS name (same account) kept pointing at this PC's LAN
    /// address and added to the certificate, so browsers at home can connect
    /// locally. Empty for none.
    pub lan_domain: String,
}

impl Default for TlsSettings {
    fn default() -> Self {
        Self {
            enabled: false,
            provider: TlsProvider::DuckDns,
            duckdns_domain: String::new(),
            own_domain: String::new(),
            email: String::new(),
            staging: false,
            ipv6: true,
            lan_domain: String::new(),
        }
    }
}

/// How the Voice page offers room voice to YarmiplayTV clients.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "camelCase")]
pub enum VoiceProvider {
    /// Built-in yv1 relay on the Syncplay port. Default. No Discord Application ID.
    #[default]
    Yv1,
    /// Optional Discord Application Lobbies. Requires the host's own Application ID.
    DiscordLobby,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "camelCase")]
pub enum TlsProvider {
    /// A DuckDNS name, validated through DuckDNS's API (no inbound port).
    #[default]
    DuckDns,
    /// A domain of the user's own pointed at this PC, validated on port 80.
    Domain,
}

/// Web pages allowed to use the Syncplay port from a browser (WebSocket and CORS).
pub fn default_web_origins() -> Vec<String> {
    [
        "https://tv.yarmiplay.com",
        "http://localhost:5173",
        "http://127.0.0.1:5173",
    ]
    .into_iter()
    .map(String::from)
    .collect()
}

/// `https://Example.com/` -> `https://example.com`; `None` unless it's an http(s) origin.
pub fn normalize_origin(origin: &str) -> Option<String> {
    let o = origin.trim().trim_end_matches('/').to_ascii_lowercase();
    let rest = o
        .strip_prefix("https://")
        .or_else(|| o.strip_prefix("http://"))?;
    let valid = !rest.is_empty()
        && !rest.contains(['/', '?', '#', ' ', '@'])
        && rest
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | ':' | '[' | ']'));
    valid.then_some(o)
}

impl Settings {
    pub fn load(path: &Path) -> Self {
        let loaded = load_durable(
            path,
            |raw| Self::parse_bytes(raw).ok(),
            |s: &Self| serde_json::to_vec_pretty(s).map_err(|e| e.to_string()),
        );
        SETTINGS_PERSIST.store(loaded.allow_persist, Ordering::SeqCst);
        if let Some(w) = loaded.warning {
            tracing::warn!("{w}");
        }
        loaded.value.unwrap_or_default()
    }

    #[cfg(test)]
    fn parse(raw: &str) -> Result<Self, serde_json::Error> {
        Self::parse_bytes(raw.as_bytes())
    }

    fn parse_bytes(raw: &[u8]) -> Result<Self, serde_json::Error> {
        let value: serde_json::Value = serde_json::from_slice(raw)?;
        let has_access = value.pointer("/syncplay/access").is_some();
        let mut s: Self = serde_json::from_value(value)?;
        // Settings from before access modes: a password meant password mode.
        if !has_access && !s.syncplay.password.is_empty() {
            s.syncplay.access = SyncplayAccess::Password;
        }
        Ok(s.normalized())
    }

    pub fn normalized(mut self) -> Self {
        self.ui.theme = normalize_theme(&self.ui.theme);
        self
    }

    /// Test build: keep copied ports, passwords and devices, but leave every
    /// server off so this copy does not bind the ports YarmiplayServerTV holds.
    pub fn leave_servers_off_after_copy(&mut self) {
        self.syncplay.enabled = false;
        self.jellyfin.enabled = false;
        self.plex.enabled = false;
        self.tls.enabled = false;
        self.syncplay.upnp = false;
        self.jellyfin.upnp = false;
        self.plex.upnp = false;
    }

    pub fn save(&self, path: &Path) -> Result<(), String> {
        if !settings_may_persist() {
            return Err("settings were not saved because the previous file could not be recovered".into());
        }
        let json = serde_json::to_vec_pretty(self).map_err(|e| e.to_string())?;
        write_atomic(path, &json)
    }

    pub fn validate(&self) -> Result<(), String> {
        let mut ports = vec![
            ("Syncplay", self.syncplay.port),
            ("Jellyfin HTTP", self.jellyfin.http_port),
            ("Jellyfin HTTPS", self.jellyfin.https_port),
        ];
        if self.plex.enabled {
            ports.push(("Plex", self.plex.port));
        }
        for (name, port) in &ports {
            if *port < 1024 {
                return Err(format!("{name} port must be between 1024 and 65535"));
            }
        }
        for (i, (a, pa)) in ports.iter().enumerate() {
            if let Some((b, _)) = ports[i + 1..].iter().find(|(_, pb)| pb == pa) {
                return Err(format!("{a} and {b} need different ports"));
            }
        }
        if self.syncplay.max_chat_message_length == 0 || self.syncplay.max_username_length == 0 {
            return Err("length limits must be at least 1".into());
        }
        if !(1..=2000).contains(&self.syncplay.relay_cache_gb) {
            return Err("the relay cache must be between 1 and 2000 GB".into());
        }
        let v = &self.syncplay;
        if !(crate::syncplay::voice::PARTICIPANTS_MIN..=crate::syncplay::voice::PARTICIPANTS_MAX)
            .contains(&v.voice_max_participants)
        {
            return Err(format!(
                "voice seats per room must be between {} and {}",
                crate::syncplay::voice::PARTICIPANTS_MIN,
                crate::syncplay::voice::PARTICIPANTS_MAX
            ));
        }
        if !(crate::syncplay::voice::BITRATE_MIN..=crate::syncplay::voice::BITRATE_MAX)
            .contains(&v.voice_max_bitrate)
        {
            return Err(format!(
                "voice bitrate must be between {} and {} bits per second",
                crate::syncplay::voice::BITRATE_MIN,
                crate::syncplay::voice::BITRATE_MAX
            ));
        }
        if !(crate::syncplay::voice::MIN_PACKET as u32..=crate::syncplay::voice::MAX_PACKET as u32)
            .contains(&v.voice_max_packet_bytes)
        {
            return Err(format!(
                "voice packet limit must be between {} and {} bytes",
                crate::syncplay::voice::MIN_PACKET,
                crate::syncplay::voice::MAX_PACKET
            ));
        }
        if !(crate::syncplay::voice::ACTIVITY_MIN..=crate::syncplay::voice::ACTIVITY_MAX)
            .contains(&v.voice_activity_per_sec)
        {
            return Err(format!(
                "voice speaking updates must be between {} and {} per second",
                crate::syncplay::voice::ACTIVITY_MIN,
                crate::syncplay::voice::ACTIVITY_MAX
            ));
        }
        match self.syncplay.access {
            a if a.uses_password() && self.syncplay.password.is_empty() => {
                return Err("Enter a Syncplay password, or choose who can join another way".into())
            }
            SyncplayAccess::Approved if self.syncplay.vanilla_mode => {
                return Err("Approved devices only needs vanilla Syncplay mode off".into())
            }
            _ => {}
        }
        Ok(())
    }
}

/// Printed by `--help`. Voice uses the Syncplay port; there is no second port.
pub const HELP: &str = "\
Comfyplay Server

Voice chat is relayed on the Syncplay port (default 8999). There is no extra
voice port to open. The Voice page in the app sets the same switch, plus the
seats, bitrate, packet size, speaking-update limit, FEC, DTX, logging, and
the voice provider. Built-in yv1 is the default. Discord Application Lobbies
are optional and need the host's own Discord Application ID.

  --voice       Turn voice chat on and save that setting
  --no-voice    Turn voice chat off and save that setting. Clients are told
                \"voice disabled on this server\"
  --minimized   Start in the tray
  --help        Show this help

  YARMIPLAYSERVERTV_VOICE=on|off|true|false|1|0
      Same switch as --voice / --no-voice. The flag wins when both are set.
      Voice still uses the Syncplay port, no extra port to open.

  YARMIPLAYSERVERTV_HOME=<folder>
  COMFYPLAY_SERVER_HOME=<folder>
      Keep settings and data in that folder.
";

/// `--voice` / `--no-voice` and `YARMIPLAYSERVERTV_VOICE`.
/// `Ok(None)` when the operator did not set either. The flag wins over the variable.
pub fn voice_override<I, S>(args: I, env: Option<&str>) -> Result<Option<bool>, String>
where
    I: IntoIterator<Item = S>,
    S: AsRef<str>,
{
    let mut from_flag: Option<bool> = None;
    let mut help = false;
    for arg in args {
        match arg.as_ref() {
            "--help" | "-h" => help = true,
            "--voice" => {
                if from_flag == Some(false) {
                    return Err("pass only one of --voice and --no-voice".into());
                }
                from_flag = Some(true);
            }
            "--no-voice" => {
                if from_flag == Some(true) {
                    return Err("pass only one of --voice and --no-voice".into());
                }
                from_flag = Some(false);
            }
            _ => {}
        }
    }
    if help {
        return Err("help".into());
    }
    if from_flag.is_some() {
        return Ok(from_flag);
    }
    match env.map(str::trim).filter(|v| !v.is_empty()) {
        None => Ok(None),
        Some(v) => parse_voice_env(v).map(Some),
    }
}

fn parse_voice_env(value: &str) -> Result<bool, String> {
    match value.to_ascii_lowercase().as_str() {
        "1" | "true" | "on" | "yes" | "enable" | "enabled" => Ok(true),
        "0" | "false" | "off" | "no" | "disable" | "disabled" => Ok(false),
        other => Err(format!(
            "YARMIPLAYSERVERTV_VOICE must be on or off (voice uses the Syncplay port, no extra port to open); got {other:?}"
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn upnp_is_off_by_default() {
        let s = Settings::default();
        assert!(!s.syncplay.upnp);
        assert!(!s.jellyfin.upnp);
        assert!(!s.syncplay.enabled && !s.jellyfin.enabled && !s.tls.enabled);
        assert_eq!(s.syncplay.voice_provider, VoiceProvider::Yv1);
        assert!(s.syncplay.discord_app_id.is_empty());
    }

    #[test]
    fn partial_json_fills_defaults() {
        let s: Settings = serde_json::from_str(r#"{"syncplay":{"port":9000}}"#).unwrap();
        assert_eq!(s.syncplay.port, 9000);
        assert_eq!(s.jellyfin.http_port, 8096);
        assert_eq!(s.syncplay.max_chat_message_length, 150);
        assert!(s.browser.enabled);
        assert!(!s.updates.auto);
        assert_eq!(s.updates.interval_minutes, 30);
        assert!(s.syncplay.file_relay && !s.syncplay.vanilla_mode);
        assert!(s.syncplay.voice);
        assert_eq!(s.syncplay.voice_provider, VoiceProvider::Yv1);
        assert!(s.syncplay.discord_app_id.is_empty());
        assert!(s.syncplay.auto_approve_password);
        assert_eq!(s.syncplay.relay_cache_gb, 10);
        assert!(!s.jellyfin.share_with_syncplay);
        assert_eq!(s.ui.theme, "lilac");
    }

    #[test]
    fn theme_defaults_to_lilac_and_keeps_classic() {
        assert_eq!(Settings::default().ui.theme, "lilac");
        let classic = Settings::parse(r#"{"ui":{"theme":"classic"}}"#).unwrap();
        assert_eq!(classic.ui.theme, "classic");
        let blue = Settings::parse(r#"{"ui":{"theme":"blue"}}"#).unwrap();
        assert_eq!(blue.ui.theme, "classic");
        let noire = Settings::parse(r#"{"ui":{"theme":"noire"}}"#).unwrap();
        assert_eq!(noire.ui.theme, "lilac");
        let unknown = Settings::parse(r#"{"ui":{"theme":"neon"}}"#).unwrap();
        assert_eq!(unknown.ui.theme, "lilac");
        let css = include_str!("../../ui/src/app.css");
        let lilac = css.split("[data-theme=\"classic\"]").next().unwrap();
        for color in [
            "#100c16", "#1a1522", "#261e33", "#a970ff", "#12051f", "#e8ecf2", "#9aa4b2", "#4cc38a",
            "#ffb74d", "#ef5350",
        ] {
            assert!(lilac.contains(color), "Lilac is missing {color}");
        }
        assert!(lilac.contains("color-mix(in srgb, var(--card-high)"));
        assert!(!lilac.contains("#101426") && !lilac.contains("#b98be6"));
        let classic_css = css.split("[data-theme=\"classic\"]").nth(1).unwrap();
        assert!(classic_css.contains("#3da5f4"));
        let page = include_str!("../../ui/index.html");
        assert!(page.contains("comfyplay.theme"));
        assert!(page.contains("logo.svg"));
        let logo = include_str!("../../ui/src/assets/logo.svg");
        assert!(logo.contains("id=\"server-front\""));
        assert!(logo.contains("id=\"prism-top\""));
        let site_logo = include_str!("../../assets/logo.svg");
        assert_eq!(logo, site_logo);
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        classic.save(&path).unwrap();
        let loaded = Settings::load(&path);
        assert_eq!(loaded.ui.theme, "classic");
    }

    #[test]
    fn copied_servers_stay_off_for_the_side_by_side_test_build() {
        let mut s = Settings::default();
        s.syncplay.enabled = true;
        s.syncplay.port = 9001;
        s.syncplay.password = "keep".into();
        s.jellyfin.enabled = true;
        s.plex.enabled = true;
        s.tls.enabled = true;
        s.syncplay.upnp = true;
        s.leave_servers_off_after_copy();
        assert!(!s.syncplay.enabled && !s.jellyfin.enabled && !s.plex.enabled && !s.tls.enabled);
        assert!(!s.syncplay.upnp);
        assert_eq!(s.syncplay.port, 9001);
        assert_eq!(s.syncplay.password, "keep");
    }

    #[test]
    fn update_interval_defaults_to_thirty_minutes_and_keeps_a_saved_choice() {
        let bare: Settings = serde_json::from_str(r#"{"updates":{"auto":true}}"#).unwrap();
        assert!(bare.updates.auto);
        assert_eq!(bare.updates.interval_minutes, 30);
        assert_eq!(bare.updates.interval().as_secs(), 30 * 60);

        let chosen: Settings =
            serde_json::from_str(r#"{"updates":{"intervalMinutes":120}}"#).unwrap();
        assert_eq!(chosen.updates.interval_minutes, 120);
        assert_eq!(normalize_update_interval(7), 30);
        assert_eq!(normalize_update_interval(1440), 1440);
        assert_eq!(Settings::default().updates.interval_minutes, 30);
    }

    #[test]
    fn vanilla_mode_turns_the_extensions_off() {
        let mut s = Settings::default();
        s.jellyfin.share_with_syncplay = true;
        assert!(s.syncplay.relay_effective() && s.share_effective());
        s.syncplay.vanilla_mode = true;
        assert!(!s.syncplay.relay_effective() && !s.share_effective());
        assert!(!s.syncplay.voice_effective());
    }

    #[test]
    fn validation_rejects_port_clashes() {
        let mut s = Settings::default();
        assert!(s.validate().is_ok());
        s.syncplay.port = 8096;
        assert!(s.validate().is_err());
        s.syncplay.port = 80;
        assert!(s.validate().is_err());

        let mut s = Settings::default();
        s.syncplay.port = 32400;
        assert!(
            s.validate().is_ok(),
            "Plex's port only counts while Plex is on"
        );
        s.plex.enabled = true;
        assert_eq!(
            s.validate().unwrap_err(),
            "Syncplay and Plex need different ports"
        );
        s.syncplay.port = 8999;
        s.jellyfin.https_port = 8096;
        assert_eq!(
            s.validate().unwrap_err(),
            "Jellyfin HTTP and Jellyfin HTTPS need different ports"
        );
    }

    #[test]
    fn plex_sharing_needs_plex_on_and_vanilla_mode_off() {
        let mut s = Settings::default();
        assert_eq!(s.plex.port, 32400);
        s.plex.share_with_syncplay = true;
        assert!(!s.plex_share_effective());
        s.plex.enabled = true;
        assert!(s.plex_share_effective());
        s.syncplay.vanilla_mode = true;
        assert!(!s.plex_share_effective());
    }

    #[test]
    fn access_mode_comes_from_the_old_password() {
        let s = Settings::parse(r#"{"syncplay":{"password":"pw"}}"#).unwrap();
        assert_eq!(s.syncplay.access, SyncplayAccess::Password);
        let s = Settings::parse(r#"{"syncplay":{}}"#).unwrap();
        assert_eq!(s.syncplay.access, SyncplayAccess::Open);
        let s = Settings::parse(r#"{"syncplay":{"password":"pw","access":"open"}}"#).unwrap();
        assert_eq!(s.syncplay.access, SyncplayAccess::Open);
        let s = Settings::parse(r#"{"syncplay":{"access":"approved"}}"#).unwrap();
        assert_eq!(s.syncplay.access, SyncplayAccess::Approved);
        let s = Settings::parse(r#"{"syncplay":{"access":"passwordOnly"}}"#).unwrap();
        assert_eq!(s.syncplay.access, SyncplayAccess::PasswordOnly);
        assert!(serde_json::to_string(&s)
            .unwrap()
            .contains(r#""access":"passwordOnly""#));
        let s = Settings::parse(r#"{"syncplay":{"autoApprovePassword":false}}"#).unwrap();
        assert!(!s.syncplay.auto_approve_password);
        assert!(serde_json::to_string(&s)
            .unwrap()
            .contains(r#""autoApprovePassword":false"#));
    }

    #[test]
    fn access_mode_validation() {
        let mut s = Settings::default();
        s.syncplay.access = SyncplayAccess::Password;
        assert!(s.validate().is_err());
        s.syncplay.access = SyncplayAccess::PasswordOnly;
        assert!(s.validate().is_err());
        s.syncplay.password = "pw".into();
        assert!(s.validate().is_ok());
        s.syncplay.access = SyncplayAccess::Password;
        assert!(s.validate().is_ok());
        s.syncplay.access = SyncplayAccess::Approved;
        assert!(s.validate().is_ok());
        s.syncplay.vanilla_mode = true;
        assert_eq!(
            s.validate().unwrap_err(),
            "Approved devices only needs vanilla Syncplay mode off"
        );
    }

    #[test]
    fn save_and_load_roundtrip() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        let mut s = Settings::default();
        s.syncplay.motd = "hi".into();
        s.save(&path).unwrap();
        assert_eq!(Settings::load(&path), s);
    }

    #[test]
    fn voice_override_flag_beats_the_environment() {
        assert_eq!(voice_override(["--minimized"], None).unwrap(), None);
        assert_eq!(
            voice_override(["--voice"], Some("off")).unwrap(),
            Some(true)
        );
        assert_eq!(
            voice_override(std::iter::empty::<&str>(), Some("0")).unwrap(),
            Some(false)
        );
        assert!(voice_override(["--voice", "--no-voice"], None).is_err());
        assert!(voice_override(std::iter::empty::<&str>(), Some("maybe")).is_err());
        let err = voice_override(["--help"], Some("on")).unwrap_err();
        assert_eq!(err, "help");
        assert!(HELP.contains("no extra"));
        assert!(HELP.contains("voice disabled on this server"));
    }

    #[test]
    fn voice_limits_default_and_reject_values_outside_the_page() {
        let s = Settings::parse(r#"{"syncplay":{"port":8999}}"#).unwrap();
        assert!(s.syncplay.voice);
        assert_eq!(s.syncplay.voice_provider, VoiceProvider::Yv1);
        assert!(s.syncplay.discord_app_id.is_empty());
        assert_eq!(s.syncplay.voice_max_participants, 8);
        assert_eq!(s.syncplay.voice_max_bitrate, 32_000);
        assert_eq!(s.syncplay.voice_max_packet_bytes, 1200);
        assert_eq!(s.syncplay.voice_activity_per_sec, 5);
        assert!(s.syncplay.voice_diagnostics && s.syncplay.voice_fec && s.syncplay.voice_dtx);
        let mut bad = s;
        bad.syncplay.voice_max_packet_bytes = 50;
        assert!(bad.validate().unwrap_err().contains("packet"));
        bad.syncplay.voice_max_packet_bytes = 1200;
        bad.syncplay.voice_max_participants = 0;
        assert!(bad.validate().is_err());
    }
}
