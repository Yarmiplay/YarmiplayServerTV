# Comfyplay Server

Host your own [Syncplay](https://syncplay.pl/) server and [Jellyfin](https://jellyfin.org/) server from the system tray on Windows, macOS, and Linux, or share your own [Plex](https://www.plex.tv/) Media Server. It's the companion to [YarmiplayTV](https://github.com/Yarmiplay/YarmiplayTV): one app on your computer gives friends a room to watch in sync and a media library to stream from.

New to Comfyplay Server? Read the [setup guide](https://servertv.yarmiplay.com/setup/) ([docs/setup.md](docs/setup.md)) or the [internet access guide](https://servertv.yarmiplay.com/internet-access/) ([docs/internet-access.md](docs/internet-access.md)).

![Control panel dashboard](docs/store/screenshots/1-dashboard.png)

## Features

- **Syncplay server:** Built-in Syncplay 1.7.6-compatible server with rooms, passwords, managed rooms with operators, chat, readiness, shared playlists, TLS, and one-time YarmiplayTV device approval. Approved people in the room can also admit a waiting device from chat (`yes` / `no`, or `approve` / `deny`), and anyone can type `version` to see the server version.
- **YarmiplayTV extras on one port:** Priority-aware file relay with disk caching so everyone can play a file one person has, including files that are still growing and live channels, in-room voice chat, browser viewing at [tv.yarmiplay.com/watch](https://tv.yarmiplay.com/watch), online subtitle passthrough for web clients, and one-tap Jellyfin or Plex sharing — all on the Syncplay port (default `8999`), or turn on **Vanilla Syncplay mode** for a standard server.
- **Zero-config Jellyfin:** Downloads and verifies unmodified Jellyfin with `ffmpeg` (pre-bundled in the Microsoft Store and Snap packages), handles first-run setup and automatic admin session recovery, browses and manages libraries, and organizes loose episodes with **Sort into shows** and **Keep sorted**. Jellyfin HTTPS stays available with a self-signed certificate until you add a domain or your own PEM files.
- **Plex Media Server integration:** Manage libraries on a Plex Media Server you install yourself (`plex.tv`) and send friend invites to Syncplay room members without touching Plex's files or seeing guests' credentials.
- **Internet access & free HTTPS:** Optional UPnP port forwarding per server (off by default), [DuckDNS](https://www.duckdns.org) or your own domain with automatic Let's Encrypt certificates, plus LAN discovery, IPv6, and an optional LAN browser name so home devices connect encrypted without NAT loopback.
- **Local-only control panel:** Lives in the system tray (or locally in a browser on `127.0.0.1:8097` via a one-time tray sign-in link) so nobody on the network can change your settings, with a categorized sidebar, optional **Start with system**, scheduled library refreshes, crash-safe settings, and rotating redacted log files.

## Download

Get the latest packages at **[servertv.yarmiplay.com](https://servertv.yarmiplay.com/)**:

- **Windows:** [Microsoft Store](https://apps.microsoft.com/detail/9P6B9C1KXFFQ) (Jellyfin built in, updated by the Store) or the standalone `.exe` installer.
- **macOS:** `.dmg` for Apple Silicon and Intel Macs.
- **Linux:** [Snap Store](https://snapcraft.io/yarmiplayservertv) (`sudo snap install yarmiplayservertv`, Jellyfin built in), `.deb` for Debian/Ubuntu (`sudo apt install ./YarmiplayServerTV.deb`), or `.AppImage`.

This test build does not check for updates or install them. Microsoft Store and Snap packages update through their stores. To watch on Android TV, phones, tablets, desktop, or the web, see [YarmiplayTV](https://tv.yarmiplay.com/) ([source](https://github.com/Yarmiplay/YarmiplayTV#readme)). The Windows test installer sits beside YarmiplayServerTV and does not replace it.

## Development

See **[docs/development.md](docs/development.md)** for prerequisites, building and running from source, CLI flags and settings keys, project layout, protocol docs, tests, CI, and publishing releases to GitHub, Microsoft Store, and Snap Store.

## Privacy

See the [privacy policy](docs/privacy.md) ([servertv.yarmiplay.com/privacy](https://servertv.yarmiplay.com/privacy/)). Comfyplay Server has no telemetry, analytics, accounts, or developer servers; every server stays off until you switch it on, credentials stay in your OS credential store, and each feature connects only to the services you configure.

## License

GPL-3.0-or-later. Syncplay and Jellyfin are separate projects by their respective authors; this app speaks the Syncplay protocol and downloads unmodified Jellyfin releases. Plex is a trademark of Plex, Inc.; this app works with a Plex Media Server you install yourself and isn't made or endorsed by Plex.
