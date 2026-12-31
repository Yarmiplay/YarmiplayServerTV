# Comfyplay Server privacy policy

Effective 26 November 2026. This policy covers the Comfyplay Server app for Windows, macOS and Linux, including
the copy from the Microsoft Store.

## Summary

Comfyplay Server doesn't collect any data. It has no accounts of its own, no analytics, no advertising and no
crash reporting, and the developer runs no servers that the app talks to. Syncplay, Jellyfin, Plex and the
other servers stay off until you switch them on. Voice chat is part of the Syncplay server and is on unless
you switch it off (or use vanilla Syncplay mode). Each feature only talks to what it needs.

## What the app sends, and to whom

- **Updates:** this test build does not check for updates. In a release copy, only when you click **Check for updates** or switch on **Automatic updates**, the app downloads
  `latest.json` and then the new installer from the project's GitHub releases. The request contains nothing
  about you or your settings; like any download it reaches GitHub from your IP address, and GitHub handles it
  under the
  [GitHub Privacy Statement](https://docs.github.com/en/site-policy/privacy-policies/github-general-privacy-statement).
  The copy from the Microsoft Store doesn't check: the Store updates it.
- **Jellyfin:** the first time you switch Jellyfin on, the app downloads Jellyfin and ffmpeg from
  `repo.jellyfin.org`. The copy from the Microsoft Store has Jellyfin built in and downloads nothing. Jellyfin
  then runs on your computer as its own program; see Jellyfin's documentation for what it does. The
  administrator account you create and the libraries you add stay in Jellyfin on your computer.
- **UPnP:** when you switch it on, the app asks your router on the local network to add and remove port
  forwards, and reads your public IP address from it.
- **DuckDNS and HTTPS:** when you switch it on, the app sends your DuckDNS token and public IP address (and,
  unless you switch off **Publish IPv6 too**, this computer's public IPv6 address) to
  [DuckDNS](https://www.duckdns.org), requests certificates from
  [Let's Encrypt](https://letsencrypt.org/privacy/) (with the contact email if you enter one), and checks the
  DNS record through
  [Google Public DNS](https://developers.google.com/speed/public-dns/privacy) and
  [Cloudflare DNS](https://developers.cloudflare.com/1.1.1.1/privacy/public-dns-resolver/).
- **Syncplay server:** people you give the address to connect to it. The names they enter, file names,
  playback state and chat are passed between them and not stored; the app's log on your computer notes who
  joined and left which room. While a certificate is loaded, the server tells connecting YarmiplayTV apps the
  certificate's name and this computer's addresses on your network, and answers YarmiplayTV discovery requests
  from devices on your local network with the same, so they can connect encrypted at home.
- **Approved devices** (when you choose **Password or approved devices** or **Approved devices only**): a
  YarmiplayTV device that asks to join sends its public key, a device name and its username. Requests you
  haven't answered, including the device's IP address, are kept in memory only and forgotten after a day or
  when the app quits. For each device you approve, the app saves its public key, name, approval date, when it
  was last seen and the username it last used, on your computer only, until you remove it. With **Approve
  devices that join with the password** on (the default), a device that joins with the server password is
  saved the same way.
- **Voice chat** (on by default once Syncplay is on, off if you switch it off, and off in vanilla Syncplay
  mode): when people in a Syncplay room talk, their audio is relayed through this computer to the other
  people in that room. The app decrypts each packet in memory only long enough to encrypt it again for the
  others. It does not record the audio, store it, or send it anywhere else, and it does not use a microphone.
  Speaking indicators are whatever each person's own app reports. Join and leave sounds play on their
  devices, not here. Voice uses the Syncplay port (default 8999). There is no extra voice port. When
  Syncplay's UPnP switch is on, the app asks the router to forward that Syncplay port only. If you choose
  Discord Application Lobbies on the Voice page and enter your own Discord Application ID, the people in the
  room get that ID and the room's lobby details from this computer, and their apps can then talk through
  Discord instead, under Discord's own privacy policy.
- **File relay** (on by default, off in vanilla Syncplay mode): YarmiplayTV users in a room can play a video
  file that someone else in the room has, and optionally pre-download upcoming playlist entries at lowest
  priority while active playback always comes first. The file's bytes travel from that person's device through your
  computer to the people watching, and are cached on your computer's disk so each part is sent only once. The
  cache only holds what was relayed, is limited to the size you set, is deleted when the app starts, after a
  day without use, or when you click **Clear cache**, and is never sent anywhere else.
- **Online subtitle passthrough for browser clients** (part of Yarmiplay extensions, off in vanilla Syncplay
  mode): because OpenSubtitles.com and Subdl do not allow direct requests from web browsers, browser users who
  explicitly enable **Online subtitles search** can send subtitle searches and downloads through `/yarmiplay/subs/*`
  on your server. Requests are rate-limited, restricted to OpenSubtitles.com and Subdl hosts, and forwarded in
  memory only; the server does not log or store subtitle queries, tokens, or downloaded subtitle files.
- **Sharing Jellyfin with Syncplay users** (off until you switch it on): the Syncplay server tells YarmiplayTV
  users that your Jellyfin is available and approves their Quick Connect sign-ins for a hidden guest account
  that can watch but not change anything. Their Jellyfin traffic can reach Jellyfin through the Syncplay port.
  Switching sharing off disables the guest account, which signs every guest out.

- **Plex** (off until you switch it on): the app talks to the Plex Media Server you installed, on your computer
  only. When you link your Plex account, the app gets a code from [plex.tv](https://www.plex.tv/about/privacy-legal/)
  for you to enter there; plex.tv then gives the app a token for your account, and the app uses it to look up
  your server and, if you share it, to manage invites. Requests to plex.tv carry a random id for this copy of
  the app and your computer's name, as Plex apps do. Plex itself is a separate program by Plex, Inc.; see its
  privacy policy for what it does.
- **Sharing Plex with Syncplay users** (off until you switch it on): the Syncplay server tells YarmiplayTV users
  that your Plex is available. When one asks for it, they send their plex.tv username, which the app sends to
  plex.tv to invite them as a Plex friend to the libraries you picked. The app keeps their plex.tv username,
  the name they used on your Syncplay server and when they asked, on your computer only, until you remove them
  or switch sharing off or sign out of Plex in the app (which both remove those invites). Their own plex.tv token is never sent to your computer.
  They then watch from your Plex directly, as with any Plex friend.

## What stays on your device

Your settings, the approved Syncplay devices, the ACME account and certificates, Jellyfin (program, database,
cache and logs), the file relay cache, and the app's rotating log files (`logs/yarmiplayservertv.log` and two
older copies) are stored only on your computer. Secrets that appear in log lines are redacted. The DuckDNS token and the Jellyfin and Plex sign-ins are kept in the
system credential store (Windows Credential Manager, macOS Keychain or the Secret Service on Linux). Your media folders
are read by Jellyfin. The app only changes them when you confirm a delete in the library browser, which deletes
the files. The control panel can only be reached from your
own computer.

Uninstalling the Microsoft Store copy deletes its data folder. For the other installers, the folders are listed
in the [setup guide](../setup/#where-things-are-stored), and you can
delete them.

## Children

The app isn't directed at children. The Syncplay server relays chat between the people who connect to it.

## Changes and contact

Changes to this policy are published on this page and in the app's source repository,
[github.com/Yarmiplay/Comfyplay Server](https://github.com/Yarmiplay/YarmiplayServerTV). Questions can be
asked in its [issues](https://github.com/Yarmiplay/YarmiplayServerTV/issues).
