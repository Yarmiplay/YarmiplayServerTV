# Microsoft Store listing and Partner Center answers

Everything Partner Center asks for, ready to paste. The app is
[9P6B9C1KXFFQ](https://apps.microsoft.com/detail/9P6B9C1KXFFQ) (package family
`Yarmiplay.YarmiplayServerTV_yxgrjh3bzf9p8`). The package is the unsigned `.msix` from the Release run's
`windows-store-msix-<version>` artifact (or `scripts/make-msix.ps1` locally); the Store signs it. Its identity
in [src-tauri/msix/AppxManifest.xml](../../src-tauri/msix/AppxManifest.xml) matches Product management >
Product identity.

The Store package has Jellyfin built in: `make-msix.ps1` downloads the release pinned in
`src-tauri/jellyfin-manifest.json`, checks its SHA-256 and unpacks it into the package's `jellyfin` folder with
a `NOTICE.txt` pointing at the GPL sources. The Store copy never downloads Jellyfin itself (Store policy 10.2.2
doesn't allow apps to download code), so a new Jellyfin version reaches it with the next Store release.

## Files

| Partner Center field | File |
|---|---|
| Package | `src-tauri/target/msix/YarmiplayServerTV-<version>.msix` |
| Desktop screenshots (1366x768 or larger) | take them of the control panel: Dashboard, Syncplay, Jellyfin, Network |
| Privacy policy URL | `https://servertv.yarmiplay.com/privacy/` (from `docs/privacy.md`) |

## Pricing and availability

**Markets:** all. **Visibility:** public. **Pricing:** free, no trial. **Release:** as soon as it passes
certification.

## Properties

**Category:** Photo & video (no subcategory), next to YarmiplayTV.
**Privacy policy URL:** the URL above. **Website:** `https://servertv.yarmiplay.com/`
**Support contact info:** `https://github.com/Yarmiplay/YarmiplayServerTV/issues`
**Product declarations:** none apply (no accessibility claim, not for Xbox, installable on removable storage
is fine). **System requirements:** x64 processor; 2 GB memory minimum, 4 GB recommended (Jellyfin
transcoding wants more).

## Age ratings (IARC)

Category "All other app types". Answer **Yes** only to "users can interact or exchange content" (the Syncplay
server relays room chat, and voice chat relays audio, between the people who connect) and, among its follow-ups, to "interactions can be
limited to invited friends" (server password). Everything else is No. The result is 3+ / Everyone with
"Users Interact". The app does not use a microphone; the people talking use theirs in YarmiplayTV.

## Store listing (English)

**Product name:** `YarmiplayServerTV` (the reserved name; also `DisplayName` in the manifest).

**Description:**

> YarmiplayServerTV hosts your own Syncplay server and Jellyfin server from the system tray. It's the companion
> to YarmiplayTV: one app on your computer gives your friends a room to watch in sync and a media library to
> stream from.
>
> SYNCPLAY SERVER
> • A Syncplay 1.7.6-compatible server built in: rooms, passwords, chat, readiness and shared playlists
> • Voice chat in a room, relayed through your PC and not recorded
> • Works with YarmiplayTV and the Syncplay desktop client
> • Encrypted connections (TLS) once a certificate is set up
>
> JELLYFIN BUILT IN
> • The official, unmodified Jellyfin server (with jellyfin-ffmpeg) comes with the app; switch it on and it runs
>   for you
> • Create the administrator account and add libraries right in the control panel
>
> WORKS WITH YOUR PLEX
> • Already run Plex Media Server? Manage its libraries from the control panel and share it with the people on
>   your Syncplay server. Plex isn't included: install it yourself from plex.tv
>
> FRIENDS OUTSIDE YOUR HOME
> • Optional UPnP port forwarding per server, off by default
> • Jellyfin HTTPS with a self-signed certificate, or free Let's Encrypt HTTPS with a DuckDNS name that renews itself
> • Approve waiting devices from room chat, and type version to see the server version
>
> Every server can be switched on and off from the control panel or the tray menu, and the control panel can
> only be reached from your own computer.
>
> No accounts, no ads, no tracking. YarmiplayServerTV is open source:
> https://github.com/Yarmiplay/YarmiplayServerTV
>
> Jellyfin and jellyfin-ffmpeg are free software under the GPL; their licence and source links are in the
> jellyfin folder of the app.
>
> YarmiplayServerTV is an independent app. It is not affiliated with or endorsed by the Syncplay project,
> Jellyfin, Plex, DuckDNS or Let's Encrypt, which are named only to describe compatibility. Plex is a trademark
> of Plex, Inc. It doesn't provide any
> videos: you share your own media.

**Product features** (one per line, 200 characters max each):

- Syncplay 1.7.6-compatible server with rooms, passwords, chat and shared playlists
- The official Jellyfin server built in, ready to switch on
- Jellyfin setup and libraries in the control panel
- Works with your own Plex Media Server: libraries and sharing (Plex not included)
- Optional UPnP port forwarding per server for friends outside your home network
- Jellyfin HTTPS with a self-signed certificate, or DuckDNS and Let's Encrypt
- Approve waiting devices from room chat; type version for the server version
- Lives in the system tray and can start with Windows
- Control panel only reachable from your own computer
- No accounts, no ads, no tracking; open source

**Search terms** (7 max): `syncplay`, `jellyfin`, `media server`, `watch party`, `watch together`,
`yarmiplaytv`, `upnp`

**Copyright and trademark info:** `© 2026 Yarmiplay`

## Submission options

**Notes for certification** (on the separate Additional testing information page, not in Submission options):

> No account is needed. The app opens its control panel and lives in the system tray; closing the window keeps
> it running, and Quit in the tray menu exits. To try it, switch on "Syncplay server" on the Dashboard; any
> Syncplay client (or YarmiplayTV) can then connect to the "On your network" address shown. Switching on
> "Jellyfin server" starts the Jellyfin server that ships inside the package (the official, unmodified
> Jellyfin release; the app downloads no code) and keeps its data in the app's LocalState folder; the
> Jellyfin page then walks through creating the administrator account. Windows may ask to allow the servers
> through the firewall. UPnP and DuckDNS are optional and off by default.

**Restricted capability runFullTrust** (why it's needed, 500 characters max):

> YarmiplayServerTV is a desktop server app. It needs full trust to listen for Syncplay connections on the
> port the user picks, run and supervise the Jellyfin server process that ships in the package, read the
> media folders the user adds to Jellyfin, ask the router for UPnP port forwards, and store the DuckDNS token
> in Windows Credential Manager.

## Each release

1. Bump the version with `python scripts/bump-version.py <version>` (the Store needs a higher package version
   than the last one) and push the version tag.
2. With [automatic submission](#automatic-submission) set up, the Release run's `msstore` job submits the
   package for certification once the GitHub release is published; otherwise download the
   `windows-store-msix-<version>` artifact from the run.
3. By hand: in Partner Center, open the app, choose **Update** on the published submission (it copies
   everything), replace the package under Packages, add "What's new" to the listing if you like, and submit.
   With automatic submission, edit the listing only after the job has run: it discards a draft submission,
   and fails while an earlier submission is still in certification.

## Automatic submission

The `msstore` job of `.github/workflows/release.yml` uses the
[Microsoft Store Developer CLI](https://learn.microsoft.com/windows/apps/publish/msstore-dev-cli/overview)
(pinned, like the action that installs it). It only works once the first submission has been published from
Partner Center. Set it up once:

1. Partner Center > Account settings > **Tenants**: associate a Microsoft Entra ID tenant (or create one).
2. Account settings > User management > **Microsoft Entra applications**: add an application with the
   **Manager** role, then create a key for it. Keys expire after one or two years; renew the secret then.
3. Repository variables `MSSTORE_TENANT_ID` and `MSSTORE_CLIENT_ID` (from the application's page) and
   `MSSTORE_SELLER_ID` (Account settings > Legal info > Developer). They aren't secret; the job is skipped
   while `MSSTORE_CLIENT_ID` is missing.
4. The key goes only into the **microsoft-store** environment (Settings > Environments), never into the
   repository's secrets or a file: `gh secret set MSSTORE_CLIENT_SECRET --env microsoft-store` asks for it
   without echoing. The environment's deployment rule lets only `v*` tags use it, so no branch, pull request
   or other workflow can read it.

To submit a release again (say the job failed), run the Release workflow by hand on the version tag (Use
workflow from: `v1.2.1`) with only **msstore** ticked: it takes the package from that tag's Release run, as
long as the artifact hasn't expired (90 days).

The Store copy doesn't check GitHub for updates; the Store updates it. It keeps its settings and data in its
own `LocalState` folder, so it doesn't share them with a copy installed from the download page.

## Snap Store

The Snap Store listing (`yarmiplayservertv`) comes from the AppStream metainfo in `packaging/linux/`: its
summary, description, screenshot (served from `https://servertv.yarmiplay.com/screenshots/`, copied there from
`docs/store/screenshots/`) and a release note per version. The release workflow uploads each release once the
repository variable `SNAP_NAME` = `yarmiplayservertv` (optionally `SNAP_CHANNEL`, default `stable`) and the
secret `SNAPCRAFT_STORE_CREDENTIALS` are set; `packaging/README.md` has the one-time setup. The credentials go
only into that GitHub Actions secret: `gh secret set SNAPCRAFT_STORE_CREDENTIALS < snap-creds` reads them from
the file without printing them, then delete the file.
