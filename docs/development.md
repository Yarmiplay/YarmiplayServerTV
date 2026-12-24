# Development

Architecture, build, test, CLI, protocol, CI, and release documentation for YarmiplayServerTV. For end-user documentation, see the [README](../README.md), [setup guide](setup.md), and [internet access guide](internet-access.md).

## Project layout

| Path | What it is |
| --- | --- |
| `src-tauri/src/syncplay/` | Built-in Syncplay server (protocol, rooms, TCP/STARTTLS listener), YarmiplayTV extensions (`ext.rs`), approved devices (`devices.rs`), chat device approval (`admission.rs`), room event hooks (`events.rs`), generic libraries protocol (`libraries.rs`, empty on a stock server), poster cache (`images.rs`), voice chat (`voice.rs`), and the first-byte switch that serves HTTP/WebSocket on the Syncplay port (`mux.rs`) |
| `src-tauri/src/relay/` | Priority-aware file relay (offers, chunk cache, scheduler, HTTP endpoints) and growing/live local files (`growing.rs`) |
| `src-tauri/src/jellyfin/` | Jellyfin download & checksum verification, process supervision, HTTPS certificate choice (`cert.rs`), `network.xml`, REST API client, episode sorting, and guest sharing |
| `src-tauri/src/paths.rs` | Absolute data/config paths, crash-safe durable writes, and recovery from `.bak` / leftover temp files |
| `src-tauri/src/logs.rs` | In-memory Logs screen buffer plus rotating redacted log files under `logs/` |
| `src-tauri/src/watchdog.rs` | Runtime heartbeat and stall logging |
| `src-tauri/src/plex/` | Local Plex Media Server detection & API, `plex.tv` account linking and friend invites, and sharing with Syncplay users |
| `src-tauri/src/net/` | UPnP port mapping, DuckDNS and ACME (DNS-01 / HTTP-01), IP detection, and the reverse proxy serving Jellyfin on the Syncplay port |
| `src-tauri/src/orchestrator.rs` | Keeps every service reconciled with saved settings |
| `ui/` | Control panel frontend (Svelte + TypeScript + Vite) |

## Building from source

You need [Node.js](https://nodejs.org) 22, [Rust](https://rustup.rs) (stable), and the [Tauri prerequisites](https://tauri.app/start/prerequisites/) for your OS. On Debian/Ubuntu:

```sh
sudo apt install libwebkit2gtk-4.1-dev libayatana-appindicator3-dev librsvg2-dev \
  libdbus-1-dev libxdo-dev libssl-dev build-essential
```

Then:

```sh
git clone https://github.com/Yarmiplay/YarmiplayServerTV
cd YarmiplayServerTV
npm install
npx tauri dev      # run with hot reload
npx tauri build    # installers in src-tauri/target/release/bundle
```

Useful environment variables and scripts:

- `YARMIPLAYSERVERTV_HOME=<folder>` — keeps all settings, certificates, Jellyfin data, and caches in a separate folder (handy for testing).
- `python scripts/update_jellyfin_manifest.py` — regenerates pinned Jellyfin versions and SHA-256 checksums in `src-tauri/jellyfin-manifest.json`.

## CLI flags, voice settings & headless server

Voice chat runs on the Syncplay port (no extra port to open) and is controlled from the **Voice** page in the control panel or **Voice chat (Syncplay port N)** in the tray menu. All changes take effect immediately without restarting; when off, clients are told `voice disabled on this server`.

- `--voice` / `--no-voice` — set the voice switch and persist it (`syncplay.voice`).
- `YARMIPLAYSERVERTV_VOICE=on|off` (also `1`/`0`, `true`/`false`) — same switch via environment; the CLI flag wins.
- `--help` — prints supported flags.
- Saved voice settings keys: `syncplay.voice`, `syncplay.voiceProvider`, `syncplay.voiceMaxParticipants`, `syncplay.voiceMaxBitrate`, `syncplay.voiceMaxPacketBytes`, `syncplay.voiceActivityPerSec`, `syncplay.voiceDiagnostics`, `syncplay.voiceFec`, `syncplay.voiceDtx`, and `syncplay.discordAppId`.
- `syncplay.voiceProvider` is `yv1` by default (built-in relay). Set it to `discordLobby` only if you want Discord Application Lobbies.
- `syncplay.discordAppId` is optional and empty by default. It is used only when `syncplay.voiceProvider` is `discordLobby`. Enter the host's own Discord Application ID; nothing is prefilled.

Run the standalone headless Syncplay + relay server (follows the same `--voice` / `--no-voice` flags):

```sh
cd src-tauri
cargo run --example syncplay_server -- <port> [password] [--voice|--no-voice]
```

## Protocol & client integration docs

- [client-integration-prompt.md](client-integration-prompt.md) — YarmiplayTV extension handshake, file relay, Jellyfin sharing, and browser WebSocket protocol
- [yarmiplaytv-device-access-prompt.md](yarmiplaytv-device-access-prompt.md) — One-time device approval flow and cryptographic device keys
- [yarmiplaytv-plex-sharing-prompt.md](yarmiplaytv-plex-sharing-prompt.md) — Plex friend invite sharing protocol
- [yarmiplaytv-managed-rooms-prompt.md](yarmiplaytv-managed-rooms-prompt.md) — Managed rooms and operator passwords
- [yarmiplaytv-home-network-prompt.md](yarmiplaytv-home-network-prompt.md) — LAN discovery and home-network TLS verification
- [VOICE_PROTOCOL.md](VOICE_PROTOCOL.md) — In-room voice chat framing and protocol

## Tests & CI

```sh
cd src-tauri && cargo test --locked   # Rust unit, protocol, relay, UPnP, ACME, Jellyfin & Plex tests. On Windows they run without administrator rights and listen on this computer only (`net::LISTEN_V4`), so neither UAC nor Windows Firewall asks about them.
npm run check                         # Svelte / TypeScript type check
npm run build                         # Production frontend bundle
```

CI (`.github/workflows/build.yml`) also runs scripted Syncplay clients (`scripts/fake_peer.py`) against the `syncplay_server` example: two standard Syncplay clients and a seeder/leecher pair (`--yarmiplay`) streaming a file through the relay.

## Releases & stores

### Versioning and tagging

Bump the version across `src-tauri/tauri.conf.json`, `src-tauri/Cargo.toml`, `package.json`, lock files, and the AppStream metainfo (`packaging/linux/com.yarmiplay.servertv.metainfo.xml`, used by the Snap Store):

```sh
python scripts/bump-version.py 2.1.6 --note "What changed."
git commit -am "Release 2.1.6"
git tag v2.1.6 && git push origin main v2.1.6
```

With the repository variable `AUTO_TAG=true` and secret `RELEASE_TAG_TOKEN` (fine-grained token with Contents read/write), `.github/workflows/tag-on-version-bump.yml` pushes the tag automatically once `Build` on `main` passes.

### GitHub Releases & updater signing

`.github/workflows/build.yml` compiles the installers (Windows, Linux, and the two macOS architectures in parallel, lipo'd into one universal app). `.github/workflows/release.yml` reuses those artifacts for the tagged commit — it does not compile again — then signs them, writes `latest.json` (`scripts/updater_manifest.py`), and publishes the GitHub Release. A tag whose Build artifacts are gone falls back to compiling. The release profile (`lto`, `codegen-units`, `opt-level`) is what ships; CI does not weaken it.

- Update signatures come from the secrets `TAURI_SIGNING_PRIVATE_KEY` and `TAURI_SIGNING_PRIVATE_KEY_PASSWORD`; the matching public key is `plugins.updater.pubkey` in `src-tauri/tauri.conf.json`. Keep a backup of the private key — without it, existing installs cannot verify updates.
- Windows code signing via SignPath is wired up in `release.yml` and gated on `SIGNPATH_ORGANIZATION_ID` and `SIGNPATH_API_TOKEN` (see comments in `.github/workflows/release.yml` before enabling).

### Microsoft Store

The app is listed on the [Microsoft Store](https://apps.microsoft.com/detail/9P6B9C1KXFFQ) (Store ID `9P6B9C1KXFFQ`). The Release workflow builds an unsigned `.msix` with Jellyfin pre-bundled (`scripts/make-msix.ps1`) as the `windows-store-msix-<version>` artifact and submits it to Partner Center when the `microsoft-store` environment secrets are configured. See [store/README.md](store/README.md) for Partner Center setup and listing text.

When running from the Store package, the app leaves updates to the Store, stores data in the package's `LocalState` folder, and uses the MSIX startup task for **Start with system**. Test locally (with Developer Mode enabled) via `./scripts/make-msix.ps1 -Register`.

### Snap Store

After the GitHub Release publishes, the `snap` job builds the snap from the release's `.deb` (`snap/snapcraft.yaml` + `packaging/linux/`), verifies startup, and uploads it to the [Snap Store](https://snapcraft.io/yarmiplayservertv). It requires repository variable `SNAP_NAME=yarmiplayservertv` and secret `SNAPCRAFT_STORE_CREDENTIALS` (optional `SNAP_CHANNEL`, default `stable`). See [packaging/README.md](../packaging/README.md) for local builds and one-time setup. To re-run only a specific store job for the latest release, trigger the `Release` workflow manually with that store's checkbox selected.
