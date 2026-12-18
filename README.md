<div align="center">

<img src="docs/images/banner-en.webp" alt="AniNest: track anime in one click, watch at ease" width="100%">

<p>
  <a href="https://github.com/1010323691/AniNest/releases/latest"><img src="https://img.shields.io/github/v/release/1010323691/AniNest?style=flat-square&amp;color=e8578a&amp;label=&amp;logo=github" height="18" alt="Latest release"></a>
  <a href="https://github.com/1010323691/AniNest/releases"><img src="https://img.shields.io/github/downloads/1010323691/AniNest/total?style=flat-square&amp;color=e8578a&amp;label=downloads" height="18" alt="Total release asset downloads"></a>
  <a href="https://github.com/1010323691/AniNest/pkgs/container/aninest"><img src="https://img.shields.io/badge/dynamic/json?url=https%3A%2F%2Fghcr-badge.elias.eu.org%2Fapi%2F1010323691%2FAniNest%2Faninest&amp;query=%24.downloadCountRaw&amp;label=pulls&amp;logo=docker&amp;logoColor=white&amp;style=flat-square&amp;color=e8578a" height="18" alt="Docker pulls (GHCR)"></a>
  <a href="LICENSE"><img src="https://img.shields.io/badge/GPL--3.0-e8578a?style=flat-square" height="18" alt="GPL-3.0"></a>
  <br>
  <a href="docs/guide/windows.en.md"><img src="https://img.shields.io/badge/Windows-x64-a9cdf2?style=flat-square" height="18" alt="Windows x64"></a>
  <a href="docs/guide/getting-started.en.md#installation"><img src="https://img.shields.io/badge/macOS-arm64-a9cdf2?style=flat-square" height="18" alt="macOS arm64"></a>
  <a href="docs/guide/android.en.md"><img src="https://img.shields.io/badge/Android-arm64-a9cdf2?style=flat-square" height="18" alt="Android arm64"></a>
</p>

<p>
  <b>English</b> · <a href="README.zh-CN.md">简体中文</a>
</p>

<p>
  <a href="https://github.com/1010323691/AniNest/releases/latest">Downloads</a> ·
  <a href="#quick-start">Quick start</a> ·
  <a href="docs/guide/online.en.md">Streaming</a> ·
  <a href="docs/guide/deploy.en.md">Deployment</a> ·
  <a href="docs/guide/faq.en.md">FAQ</a>
</p>

</div>

**AniNest (番栖) is an open-source app for following and watching anime.**

Find a show on the airing calendar, then pick a source for each episode or let AniNest download and organize new releases. Use it on Windows, macOS, Android or a NAS running Docker.

> [v1.0.6](https://github.com/1010323691/AniNest/releases/tag/v1.0.6) fixes fullscreen alignment on mobile and a gray status bar when launching AniNest from the iPhone Home Screen.
>
> Download the desktop app or Android APK from [Releases](https://github.com/1010323691/AniNest/releases/latest). For remote playback, update the desktop app and Docker server together.

## Choose how to watch

| Feature | Online | Library |
| --- | --- | --- |
| Discover and follow | ✓ | ✓ |
| Pick a source and stream per episode | ✓ | — |
| Download new and missing episodes automatically | — | ✓ |
| Organize files automatically | — | ✓ |
| Play existing library files | Preferred when available | ✓ |
| Prepare new files for media servers | — | ✓ |
| Storage | Temporary cache | Download and library folders |
| Standalone Android app | ✓ | — |

**Online mode** lets you watch an aired episode on demand. Compare releases and measured speeds, then select one to start buffering.

**Library mode** builds a collection. Set your folders and preferences once and AniNest handles each new episode as shown below.

<p align="center"><img src="docs/images/workflow-en.webp" alt="Discover → Subscribe → Auto-download → Organize → Play" width="100%"></p>

## Highlights

<img src="docs/images/feature-discover.webp" alt="" width="36" align="left">

**Discover**<br>
Browse seasons and airing schedules or search for a show to see its details.

<img src="docs/images/feature-follow.webp" alt="" width="36" align="left">

**Follow**<br>
Manage subscriptions in My Anime, set download ranges for long series and spot missing episodes.

**Stream** · [Streaming guide](docs/guide/online.en.md)<br>
Compare live speeds per episode, prebuffer the next episode and resume after switching sources.

<img src="docs/images/feature-pick.webp" alt="" width="36" align="left">

**Choose releases**<br>
Filter by group, subtitles and resolution. Set fallbacks, upgrade releases and replace stalled downloads.

<img src="docs/images/feature-engine.webp" alt="" width="36" align="left">

**Download**<br>
Manage tasks, speed and seeding limits with the built-in libtorrent engine.

<img src="docs/images/feature-library.webp" alt="" width="36" align="left">

**Organize**<br>
Group seasons by series, file movies separately and save space with hard links on the same filesystem.

<img src="docs/images/feature-play.webp" alt="" width="36" align="left">

**Watch**<br>
Resume in the shared player. Subtitle and audio options, intro skips and desktop enhancements depend on the platform and source.

<img src="docs/images/feature-dualmode.webp" alt="" width="36" align="left">

**Connect**<br>
Use desktop locally or connect to a NAS. Browsers share server data. Android keeps its own history.

## Quick start

| Platform | Installation and use |
| --- | --- |
| [Windows](docs/guide/windows.en.md) | Windows 10 / 11 x64. Get the `-setup.exe` installer and run locally or connect to a NAS. |
| [macOS](docs/guide/getting-started.en.md#installation) | Apple silicon. Get the `.dmg` and run locally or connect to a NAS. |
| [Android](docs/guide/android.en.md) | ARM64, Android 8.0+. Standalone streaming. |
| [NAS / Docker](docs/guide/deploy.en.md) | Centralize downloads and share server data across browsers and desktop clients. |

Get the desktop app from [Releases](https://github.com/1010323691/AniNest/releases/latest). During [setup](docs/guide/getting-started.en.md#first-launch-setup), run locally or connect to a NAS. A phone browser shares NAS progress. Standalone Android keeps its own records.

[Add a source and test connectivity](docs/guide/sources.en.md). In Online mode, pick an episode and a source. In Library mode, confirm folders, follow a show and play it from My Anime after import.

## [Documentation](docs/README.en.md)

[Player compatibility](docs/guide/online.en.md#platform-limits) · [Following and downloads](docs/guide/subscription.en.md) · [Library](docs/guide/library.en.md) · [Backups](docs/guide/data.en.md) · [FAQ](docs/guide/faq.en.md) · [Development (Chinese)](docs/dev/development.md)

## Disclaimer

AniNest is a tool that runs locally. It **does not provide, host or distribute any video content**, and it has no built-in source site addresses.

<details>
<summary>Full disclaimer</summary>

- AniNest is a tool that runs locally. It **does not provide, host or distribute any video content**, and it has no built-in source site addresses. All content comes from third-party sites that users add themselves, and AniNest has no affiliation with those sites.
- You are responsible for making sure the sources you add and the content you download are legal, for following the laws of your country or region, and for respecting the rights of copyright holders. Please support official releases.
- Any consequences of using this software (including but not limited to copyright disputes, data loss, and device or network problems) are borne by the user; the developers accept no liability.
- Show information comes from Bangumi's public API; copyright belongs to the original authors and rights holders.
- Air times, end dates, translated titles and other supplementary data come from [bangumi-data](https://github.com/bangumi-data/bangumi-data) (CC BY 4.0), filtered and cross-checked against Bangumi before use; opening and ending times come from [AniSkip](https://api.aniskip.com).
- This software is provided "as is", without warranty of any kind, express or implied; see sections 15 and 16 of the GPL-3.0.

</details>

**Privacy and data usage** · AniNest has no telemetry. BT speed tests, prebuffering and playback cache data and may upload verified pieces to peers. Review [network usage](docs/guide/sources.en.md#probing-and-data-usage) before using metered data.

## Acknowledgements

| Project | Used for |
| --- | --- |
| [libtorrent-rasterbar](https://github.com/arvidn/libtorrent) | BT download engine |
| [mpv](https://mpv.io/) | Desktop player (including [FFmpeg](https://ffmpeg.org/) and [libass](https://github.com/libass/libass)) |
| [AndroidX Media3](https://github.com/androidx/media) | Android playback with the FFmpeg audio decoder extension |
| [Tauri](https://tauri.app/) | Desktop and Android app framework |
| [Bangumi](https://bgm.tv/) | Show information API |
| [bangumi-data](https://github.com/bangumi-data/bangumi-data) | Air times, end dates, translated titles and other supplementary data (CC BY 4.0) |
| [AniSkip](https://api.aniskip.com) | Opening and ending times |

And many other open-source libraries such as Tokio, axum, SQLx, React and Vite. Full license texts for third-party components ship with the installers and the Docker image; see [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md).

## License

AniNest is released under the [GNU General Public License v3.0 (GPL-3.0-only)](LICENSE): you may use, modify and redistribute it freely; if you distribute a modified version, it must also be open source under GPL-3.0 and keep the copyright and license notices. Third-party components shipped with the app follow their own licenses.

<p align="center"><img src="docs/images/mascot-wave.webp" alt="The mascot Fanqi" width="240"></p>

<p align="center"><sub>Made with ❤ for anime fans · The mascot "Fanqi" and the README artwork were made for this project</sub></p>
