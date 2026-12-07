# Getting started

[简体中文](getting-started.md) · **English**

## Installation

<p align="center"><img src="../images/deploy.webp" alt="Windows and macOS desktop editions, NAS / Docker server edition" width="100%"></p>

| Platform | Edition | How to install |
| --- | --- | --- |
| Windows 10 / 11 (x64) | Desktop | Download `AniNest_<version>_x64-setup.exe` from [Releases](https://github.com/1010323691/AniNest/releases) and double-click to install; the mpv player is bundled. See [Windows desktop](windows.en.md) |
| macOS (Apple silicon) | Desktop | Download `AniNest_<version>_aarch64.dmg` from [Releases](https://github.com/1010323691/AniNest/releases) and drag it into "Applications" (mpv bundled on macOS 15+) |
| NAS / Docker (linux/amd64) | Server | `docker compose up -d`, then open `http://<host>:8686` in a browser. See [NAS / Docker deployment](deploy.en.md) |

Each installer comes with a `.sha256` checksum file.

**macOS note**: the installer is unsigned. If macOS blocks it on first launch, right-click the app and choose "Open". The app bundles mpv (requires macOS 15 or later); on older versions install mpv separately: download mpv.app from the [mpv website](https://mpv.io/) and drag it into "Applications", or run `brew install --cask mpv`.

**NAS / Docker**: works on UGREEN, Synology, QNAP and other NAS devices, or any computer with Docker.

```bash
git clone https://github.com/1010323691/AniNest.git && cd AniNest/deploy
cp .env.example .env    # adjust port, media directory and updater token as needed
docker compose up -d
```

To build from source: for the desktop edition see the [development guide](../dev/development.md) (in Chinese), for the Windows installer see [Windows build](../dev/build-windows.md) (in Chinese), and for the Docker image see [NAS / Docker deployment](deploy.en.md#building-from-source).

## First-launch setup

On a fresh desktop install, AniNest first asks you to choose a **run mode**:
- **Local Standalone Mode**: runs tracking, downloading and playback locally, then walks through the three-step setup below (existing users keep Local Mode and all existing data on upgrade).
- **Remote Client Mode**: enter your NAS / Docker server URL, test the connection and sign in to share the server's library without starting a local download engine.

Local Mode and the server edition then go through a three-step setup (the server edition first asks you to set a web access password):

1. **Choose where to store anime**: the download directory and the library directory. Put both on the same disk so organizing uses hard links and does not take up double the space.
2. **Add a source site**: paste the links of the source sites you use and the format is detected automatically. AniNest has no built-in source sites; skip this step and you can only browse, not download. See [Source sites](sources.en.md).
3. **Network check**: tests whether Bangumi can be reached directly. If not, it recommends a working fallback data source that you can enable with one click. See [Network and fallback data sources](network.en.md).

You can skip the setup and fill these in later under "Settings".

## Required configuration

| Item | Where | Required? | What happens if not set |
| --- | --- | --- | --- |
| Save location | Settings → Storage | Worth confirming | The desktop edition defaults to `AniNest/Downloads` (downloads) and `AniNest/Anime` (library) under the system "Videos" folder; the server edition uses `MEDIA_DIR` in `.env` |
| Source sites | Settings → Sources | **Required** | You can only browse shows; following a show finds and downloads nothing |
| Network | Settings → Advanced → Network | **Required in mainland China** | Bangumi is unreachable, so Discover, Schedule and anime details fail to load. Pick a "Fallback data source" or enter a proxy |

All settings are saved automatically in the local data directory; see [Data and backup](data.en.md) for its location.

## Start following

Find a show in "Discover" or "Schedule" and click "Follow". Checking, downloading and adding to the library then happen automatically, and downloaded episodes play directly from "My Anime".

- To pick a fansub group before following: set "Settings → Preferences → Release selection" to "Pick a group"; see [Following and release selection](subscription.en.md).
- To get notifications on your phone: turn on Telegram or Bark in "Settings → Advanced → Notifications" (the desktop edition uses system notifications by default); see [Features](features.en.md#notifications).
- For existing anime folders: register them in place with "My Anime → Import local anime"; see [Library organization](library.en.md#import-existing-shows).

## Updates

All three editions update the same way: AniNest checks for a new version at startup and every 6 hours after that. When one is found, a dialog shows what's new; click "Update now" and your data is unaffected. If you don't want to upgrade, choose "Skip this version". You can also click "Check for updates" at the bottom of the left sidebar (it turns into a pink "Update available" when a new version is found). One-click updating in the Docker edition relies on the updater container in the compose file; see [NAS / Docker deployment](deploy.en.md#updating).
