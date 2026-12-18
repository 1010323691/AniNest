# Getting started

[简体中文](getting-started.md) · **English** · [All guides](../README.en.md)

> Download the desktop app or Android APK from [Releases](https://github.com/1010323691/AniNest/releases/latest). For remote playback, update the desktop app and Docker server together.

## Installation

<p align="center"><img src="../images/deploy.webp" alt="Windows and macOS desktop editions, NAS / Docker server edition" width="100%"></p>

| Platform | Edition | How to install |
| --- | --- | --- |
| Windows 10 / 11 (x64) | Desktop | Download `AniNest_<version>_x64-setup.exe` from [Releases](https://github.com/1010323691/AniNest/releases) and double-click to install; the mpv player is bundled. See [Windows desktop](windows.en.md) |
| macOS (Apple silicon) | Desktop | Download `AniNest_<version>_aarch64.dmg` from [Releases](https://github.com/1010323691/AniNest/releases) and drag it into "Applications" (mpv bundled on macOS 15+) |
| NAS / Docker (linux/amd64) | Server | Deploy the server using the linked guide, then open `http://<host>:8686` in a browser. See [NAS / Docker deployment](deploy.en.md) |
| Android 8.0+ (ARM64) | Standalone | [Install the APK](android.en.md). No always-on computer or NAS required. |

Use the matching `.sha256` file to verify the Windows installer.

**macOS note**: the app is ad-hoc signed without a Developer ID certificate. If macOS blocks it on first launch, right-click the app and choose "Open". The app bundles mpv (requires macOS 15 or later); on older versions install mpv separately: download mpv.app from the [mpv website](https://mpv.io/) and drag it into "Applications", or run `brew install --cask mpv`.

For source builds see [development](../dev/development.md) and [Windows builds](../dev/build-windows.md) (Chinese).

## First-launch setup

Choose where to keep your data, then choose how to watch.

- **Local desktop**. Select Local Standalone Mode to keep settings, progress and files on this computer.
- **NAS browser**. Open `http://<host-address>:8686`, set the web password and configure the server. Phone browsers can sign in too.
- **Remote desktop**. Select Remote Client Mode, enter that address, test the connection, save and sign in. Server settings apply. Your local data stays separate.
- **[Standalone Android](android.en.md)**. Add sources and test the network. This app runs Online mode on the phone without connecting to a NAS.

## Required configuration

1. On supported hosts choose Library or Online. For Library, confirm download and library folders on the same filesystem where possible (one `/data` mount in Docker). Online skips folder setup. Older servers without a mode selector still support Library.
2. During setup or in Settings → Sources, add a [source](sources.en.md) you have permission to use. Browsing metadata works without one. Finding releases requires an enabled site or a custom RSS feed for the show.
3. Run the network check. If Bangumi is unavailable, choose a [fallback or proxy](sources.en.md#network-check).

Settings → Current mode changes how the current host follows shows for all connected clients. The desktop local/remote selector changes which host you use.

## Start following

Browse seasons or search in Discover, or check local airing times in Schedule. Open a show, check the synopsis and episodes, then follow it to add it to My Anime.

- **Online**. Choose an aired episode, check the release and let it buffer. Existing files take priority. You can also watch without following. See [Online mode](online.en.md).
- **Library**. Choose a download range for shows over 25 episodes. After confirming, wait for selection, download and [import](library.en.md), then play from My Anime. For delays, check [release selection](subscription.en.md) and the [FAQ](faq.en.md).

**Web anime (WEB)**: Bangumi's WEB entries (mostly Western animation and children's shows) are hidden by default. If you need to follow shows that premiere online, turn them on in "Settings → Advanced → Network"; once enabled they appear only in search results.

## Updates

Check for updates in the desktop app. Update remote clients and servers separately. Docker one-click updates require the [updater](deploy.en.md#updating). Android upgrades require an APK signed with the same key.

## Interface and system

Choose Chinese or English and a light, dark or system theme. On desktop, configure the tray and launch at login in Settings → General. See [data and backups](data.en.md) for moving follows and progress, or [notifications](subscription.en.md#notifications) for new episodes.
