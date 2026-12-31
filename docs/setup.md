# Comfyplay Server Setup Guide

Comfyplay Server lets you host your own **Syncplay server** and **Jellyfin server** directly from your computer's system tray on Windows, macOS, and Linux. It pairs with [YarmiplayTV](https://tv.yarmiplay.com/) so your friends and family get a private room to watch video together in sync and a media library to stream from.

> **Tip:** If you want your friends to connect over the internet from outside your home network, see the companion [Internet Access Guide](../internet-access/).

---

## Table of contents

- [Installation](#installation)
  - [Windows](#windows)
  - [macOS](#macos)
  - [Linux](#linux)
- [First run & dashboard](#first-run--dashboard)
  - [Sidebar and per-server UPnP](#sidebar-and-per-server-upnp)
  - [System tray operation](#system-tray-operation)
  - [Web control panel in a browser](#web-control-panel-in-a-browser)
  - [Start with system](#start-with-system)
- [Syncplay server](#syncplay-server)
  - [Configuring the port](#configuring-the-port)
  - [Access control (Who can join)](#access-control-who-can-join)
  - [Approving YarmiplayTV devices](#approving-yarmiplaytv-devices)
  - [Managed rooms & room operators](#managed-rooms--room-operators)
- [YarmiplayTV extras](#yarmiplaytv-extras)
  - [File relay](#file-relay)
  - [Jellyfin sharing with room guests](#jellyfin-sharing-with-room-guests)
  - [Plex sharing with friend invites](#plex-sharing-with-friend-invites)
  - [Vanilla Syncplay mode](#vanilla-syncplay-mode)
- [Jellyfin media server](#jellyfin-media-server)
  - [Automatic zero-config setup](#automatic-zero-config-setup)
  - [Automatic admin session recovery](#automatic-admin-session-recovery)
  - [Adding libraries](#adding-libraries)
  - [Sort into shows](#sort-into-shows)
- [Plex Media Server integration](#plex-media-server-integration)
- [Updates](#updates)
- [Where things are stored](#where-things-are-stored)
- [Uninstalling](#uninstalling)

---

## Installation

### Windows

You have two easy ways to install on Windows 10 or 11 (64-bit):

1. **Microsoft Store (Recommended):** Install from the [Microsoft Store](https://apps.microsoft.com/detail/9P6B9C1KXFFQ). The Store edition has Jellyfin pre-bundled (no extra downloads needed) and updates automatically in the background.
2. **Standalone installer (.exe):** Download it from the [download page](../#download). This test build installs beside an existing YarmiplayServerTV: it uses its own name, folder, shortcuts and uninstall entry, and it does not stop or uninstall YarmiplayServerTV. Settings are copied, not moved. Servers stay off after that copy so they do not take the ports the old app is using. If Windows SmartScreen displays a warning, click **More info** and select **Run anyway**. This test build does not update itself.

### macOS

Supported on macOS 11 (Big Sur) or newer on both Apple Silicon (M1/M2/M3/M4) and Intel Macs:

1. Download the disk image (`.dmg`) from the [download page](../#download).
2. Open the disk image and drag **Comfyplay Server** into your **Applications** folder.
3. The first time you launch the app, right-click (or Control-click) Comfyplay Server in Applications and choose **Open**, then confirm with **Open**.
4. If macOS reports the application is damaged, open Terminal and run:
   ```sh
   xattr -cr /Applications/Comfyplay Server.app
   ```

### Linux

Packages are provided for 64-bit Linux distributions with a desktop environment that supports system tray icons:

- **Snap Store (Recommended):**
  ```sh
  sudo snap install yarmiplayservertv
  ```
  The Snap edition includes Jellyfin pre-packaged and updates automatically. If you want it to store passwords in your desktop keyring rather than an owner-only file, run:
  ```sh
  sudo snap connect yarmiplayservertv:password-manager-service
  ```
- **Debian / Ubuntu (.deb):** Download the `.deb` package and install it via:
  ```sh
  sudo apt install ./YarmiplayServerTV.deb
  ```
- **Standalone AppImage:** Download the `.AppImage`, make it executable, and run it:
  ```sh
  chmod +x YarmiplayServerTV.AppImage
  ./YarmiplayServerTV.AppImage
  ```

> **Note for GNOME users:** Install the **AppIndicator and KStatusNotifierItem Support** GNOME Shell extension to view the system tray icon.

---

## First run & dashboard

### Sidebar and per-server UPnP

The sidebar groups the control panel into Dashboard, Syncplay and Voice, then **Servers** (Jellyfin, Plex, Network) and **App** (Logs, About). Each item has an icon and a status dot when that service needs attention.

The Dashboard has a UPnP toggle for each server that is switched on, so you can forward Syncplay, Jellyfin or Plex independently. If no server is on, the Dashboard asks you to switch one on first.

### System tray operation

When launched, Comfyplay Server minimizes to your system tray (menu bar on macOS). Closing the control panel window leaves the servers running uninterrupted in the background.

Click the tray icon anytime to bring up the control panel, or right-click to view the context menu:
- **Show Window:** Brings the control panel to the foreground.
- **Open in Browser:** Opens the web-based control panel in your default browser.
- **Syncplay / Jellyfin:** Quick toggles to start or stop individual servers.
- **Quit:** Gracefully stops all active servers and quits the application.

### Web control panel in a browser

You can manage your servers from any web browser on your computer:
1. Right-click the tray icon and select **Open in Browser**.
2. This connects securely to `127.0.0.1:8097` using a single-use authentication token.
3. The web control panel is strictly bound to `127.0.0.1` (localhost), ensuring no one on your local network or the internet can ever reach or modify your server settings.

### Start with system

Toggle **Start with system** on the Dashboard or via the tray context menu to have Comfyplay Server start automatically and quietly in the tray whenever you log in to your computer.

---

## Syncplay server

The built-in Syncplay server is fully compatible with official Syncplay 1.7 clients as well as YarmiplayTV.

### Configuring the port

The default Syncplay port is `8999`. You can change this on the **Syncplay** page. Changing the port will restart the Syncplay server and disconnect any active clients.

### Access control (Who can join)

You can configure exactly who is permitted to connect to your Syncplay server:

- **Anyone:** Anyone who knows your address can connect and join any room.
- **Password only:** All users must provide the server password you define.
- **Password or approved devices:** Friends with YarmiplayTV devices you have approved connect seamlessly without typing a password; other clients must enter the password. **Approve devices that join with the password** is on by default: a YarmiplayTV device that enters the password is added to the approved list, so it can join without the password next time.
- **Approved devices only:** Only explicitly approved YarmiplayTV devices can join. Standard Syncplay clients without approval keys are turned away.

### Approving YarmiplayTV devices

When a friend attempts to connect using YarmiplayTV under an approved-device access policy:
1. The device presents a verification code on screen (e.g. `3F2A-91BC-04DE-7710`).
2. A pending approval notification appears on your **Dashboard** and **Syncplay** page showing the matching code, device name, username, and IP address.
3. Compare the codes and click **Approve** or **Deny**.
4. Once approved, the client saves a cryptographically signed device key unique to your server. It will remain approved across server restarts and updates until you click **Remove**.

When a waiting device has joined a room, the server also posts a notice in that room: the person wants to join, and approved people already in the room can reply `yes` or `no`, or `approve <name>` / `deny <name>`. Type `pending` to list who is waiting. Only an approved device in that same room can use these commands; anyone else typing them is ordinary chat. If several people are waiting, use `approve` with the name (and IP address if two people share a name).

Anyone in a room can type `version` as the whole chat message. The server replies with its Comfyplay Server version and the Syncplay protocol version, and does not show the command itself.

### Managed rooms & room operators

Managed rooms give room operators exclusive control over play, pause, seeking, and the shared playlist—ideal for large movie watch parties:
- Any user can create a managed room from Syncplay (**Room → Create managed room**) or you can create one directly from the **Syncplay** page in the control panel.
- Managed rooms are assigned a secure operator password. Anyone who knows the password can become an operator by choosing **Identify as room operator**.
- Room passwords persist across server restarts. Click **Reset all managed-room passwords** if you ever wish to revoke existing operator passwords.

---

## YarmiplayTV extras

When connecting with YarmiplayTV, clients unlock powerful integrated features on the same Syncplay port with no extra configuration:

### File relay

When watching a video file that only one person in the room possesses, the **File relay** feature automatically streams parts of the video from that user's device through your server to other viewers.
- **Intelligent chunk caching:** Relayed video chunks are cached locally on your disk so that identical chunks are never downloaded more than once, even if five people join the room at different times.
- **Disk limits:** You can set the maximum relay cache size on the Syncplay page (10 GB default). Comfyplay Server guarantees at least 2 GB of free disk space remains untouched.
- **Automatic cleanup:** The cache is cleaned on application start and whenever files have gone unused for 24 hours. You can also click **Clear cache** at any time.
- **Growing and live files:** When a file is still being written, including a live channel, viewers can start playing as bytes arrive. The room listing marks those files, and a request past the bytes written so far waits or returns "range not satisfiable" once the file has finished.

### Jellyfin sharing with room guests

Share your home media library with friends in your watch room without handing out your personal credentials:
- Toggle **Share with Syncplay users** on the **Jellyfin** page.
- YarmiplayTV clients in your Syncplay rooms can connect to your Jellyfin in one tap.
- The server provisions a restricted guest account via Jellyfin Quick Connect that can stream media but cannot delete files or modify server configurations.
- Turning off Jellyfin sharing instantly revokes the guest account and logs out all guest sessions.

### Plex sharing with friend invites

If you run a Plex Media Server, you can invite room members directly:
- Turn on **Share with Syncplay users** on the **Plex** page.
- When a room member requests access, your server automatically sends an invite to their `plex.tv` username granting access to the specific Plex libraries you selected.
- Turning off Plex sharing, or signing out of Plex in the app, withdraws the invited shares without affecting friends you added manually in Plex. Switching Plex itself off leaves them in place.

### Vanilla Syncplay mode

If you only want standard Syncplay functionality without any YarmiplayTV extensions, turn on **Vanilla Syncplay mode**. This disables file relaying, voice chat, Jellyfin sharing, Plex sharing, and device key negotiations, giving you a 100% standard Syncplay server.

**Voice** has its own page in the sidebar. **Voice chat** (on by default) lets people in a room talk through this PC. Audio is not recorded. The page states that voice is relayed on the Syncplay port (the port number on that page, `8999` unless you changed it). There is no extra port to open or forward. The same on/off switch is in the tray menu. Turning it, or any other control on the Voice page, takes effect immediately. No restart. The page also shows whether voice is on, a note when vanilla Syncplay mode forces it off, and how many people are in voice in each room. Seats per room, bitrate, packet size, speaking updates per second, FEC, DTX, and dropped-frame logging are on that page too. **Voice provider** is on that page too: **Built-in relay (yv1)** is the default and needs no Discord Application ID. **Discord Application Lobbies** is optional; when selected, enter your own Discord Application ID. The ID is empty by default and is never prefilled. With Syncplay's UPnP switch on, the Syncplay TCP port is forwarded and voice rides on it. Either this switch or the switch in YarmiplayTV being off means no voice connection. When voice is off, clients are told `voice disabled on this server`.

The master switch is `syncplay.voice` in the settings file, `--voice` / `--no-voice` on the command line, and `YARMIPLAYSERVERTV_VOICE=on` or `off`. The flag wins over the variable and stays in step with the Voice page and the tray. The other Voice page controls are `syncplay.voiceProvider` (`yv1` by default, or `discordLobby`), `syncplay.voiceMaxParticipants`, `syncplay.voiceMaxBitrate`, `syncplay.voiceMaxPacketBytes`, `syncplay.voiceActivityPerSec`, `syncplay.voiceDiagnostics`, `syncplay.voiceFec`, `syncplay.voiceDtx`, and the optional `syncplay.discordAppId`. See `--help`.

---

## Jellyfin media server

Comfyplay Server makes running Jellyfin effortless.

### Automatic zero-config setup

On first launch (for standalone packages), Comfyplay Server downloads an official, unmodified Jellyfin build with ffmpeg transcoder support from `repo.jellyfin.org`, verifies its cryptographic checksum, and starts it on port `8096` (HTTP) and `8920` (HTTPS). Microsoft Store and Linux Snap packages already have Jellyfin included.

Jellyfin HTTPS stays on whenever Jellyfin is on. The Jellyfin page shows which certificate the HTTPS port is using. Leave the certificate and key file fields empty to choose automatically: your Network page Let's Encrypt certificate if you have one, otherwise a self-signed certificate for this computer. You can also point those fields at your own PEM certificate and key. If a chosen file cannot be loaded, the page shows a warning and falls back. If the HTTP or HTTPS port is already in use, the error names that port.

You do not need to walk through Jellyfin's initial setup wizard. The control panel automatically configures language settings, remote access permissions, and Quick Connect support.

### Automatic admin session recovery

Comfyplay Server **owns and manages Jellyfin**:
- On initial run, create your administrator username and password in the control panel.
- The server stores the authentication token securely in your operating system's credential vault.
- If the token is ever lost or Jellyfin is restarted, Comfyplay Server queries Jellyfin's local database directly and seamlessly re-provisions an administrator session. You never get locked out.

### Adding libraries

1. On the **Jellyfin** page, click **Add library**.
2. Give your library a display name, choose the content type (Movies, TV Shows, Music, etc.), and select the folder on your hard drive where the media is stored.
3. Click **Refresh libraries** whenever you add new media files. Jellyfin scans every library, and the list on the page reloads. A library whose folders were deleted or are empty is removed from the list, unless the drive they are on is not connected. The files themselves are left where they are.

### Sort into shows

Loose episode downloads in a folder can appear disorganized in media centers. Comfyplay Server includes a built-in **Sort into shows** organizer:
- Analyzes filenames in standard scene naming (`Show.S01E05`), numbered release conventions (`[Group] Show - 05 (1080p).mkv`), and episode prefixes (`Show Ep 5`).
- Shows you an exact preview of planned moves into structured directories (`Show Name/Season 01/`).
- Moves matching subtitle files (`.srt`, `.ass`) along with the video.
- Preserves Syncplay file hashes and never overwrites existing files.
- Enable **Keep sorted** to monitor your download folder and organize incoming files automatically once they have finished downloading. **Undo last sort** also switches it off for that folder.

---

## Plex Media Server integration

If you prefer Plex Media Server, you can install it from [plex.tv](https://www.plex.tv/media-server-downloads/):
1. Switch on **Plex Media Server** on the **Plex** page. Comfyplay Server detects when Plex is running locally on port `32400`.
2. Click **Link your Plex account**. The control panel displays a 4-letter link code.
3. Visit [plex.tv/link](https://plex.tv/link) in your browser, enter the code, and confirm.
4. Manage which Plex libraries are visible and shared with your Syncplay watch parties.

---

## Updates

This test build does not check for updates or install them.

- **Microsoft Store & Snap:** Automatically kept up-to-date by your operating system.
- **Standalone Windows (.exe, including an older .msi install) & Linux (.deb / AppImage):**
  - Click **Check for updates** on the Dashboard or tray menu to check for new releases.
  - Turn on **Automatic updates** to check periodically and automatically update when no active Syncplay rooms are in use. Jellyfin libraries are scanned for new files on that same schedule. Media files are only deleted when you confirm a delete in the library browser.
  - Every update binary is cryptographically verified against the developer's release signing key before installation.

---

## Where things are stored

Your media files are never moved or modified without your permission. Configuration files, databases, and logs are kept in standard per-user directories:

- **Windows:**
  - Settings: `%APPDATA%\Comfyplay\Comfyplay Server\config`
  - Jellyfin data, database & relay cache: `%LOCALAPPDATA%\Comfyplay\Comfyplay Server\data`
  - This test build copies settings from `%APPDATA%\Yarmiplay\YarmiplayServerTV` and data from `%LOCALAPPDATA%\Yarmiplay\YarmiplayServerTV`. The old folders stay in place.
- **Windows (Microsoft Store):**
  - Isolated inside `%LOCALAPPDATA%\Packages\Yarmiplay.YarmiplayServerTV_<id>\LocalState`
- **macOS:**
  - `~/Library/Application Support/com.Comfyplay.Comfyplay-Server`
  - Copied from `~/Library/Application Support/com.Yarmiplay.YarmiplayServerTV` on first launch. The old folder stays in place.
- **Linux:**
  - Settings: `~/.config/comfyplayserver`
  - Data: `~/.local/share/comfyplayserver`
  - Copied from `~/.config/yarmiplayservertv` and `~/.local/share/yarmiplayservertv`. The old folders stay in place.
- **Linux (Snap):**
  - `~/snap/yarmiplayservertv/current/`

Settings and the approved-device list are written crash-safe: a previous copy is kept as a `.bak` file, and a damaged file is moved aside and restored from that backup when possible. Application logs are written under the data folder as `logs/yarmiplayservertv.log`, rotating at 1 MiB with two older files kept. Secrets in those lines are redacted.

Authentication tokens (DuckDNS API token, Jellyfin admin session, and Plex tokens) are saved securely in your operating system's native credential vault:
- Windows Credential Manager
- macOS Keychain
- Linux Secret Service (libsecret / GNOME Keyring / KWallet)

---

## Uninstalling

To cleanly remove Comfyplay Server:
1. If enabled, toggle off **Start with system** on the Dashboard.
2. Select **Quit** from the system tray menu to stop all servers and cleanly release any active UPnP port mappings.
3. Uninstall the app through your operating system:
   - **Windows:** Open **Settings > Apps > Installed apps**, find Comfyplay Server, and select **Uninstall**.
   - **macOS:** Drag Comfyplay Server from Applications to Trash.
   - **Linux:** Run `sudo apt remove yarmiplay-server-tv` or `sudo snap remove yarmiplayservertv`.
4. (Optional) Delete the data folders listed in [Where things are stored](#where-things-are-stored) to remove all server settings, Jellyfin databases, and cached files.
