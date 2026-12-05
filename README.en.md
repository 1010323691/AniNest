<div align="center">

<img src="docs/images/banner-en.webp" alt="AniNest: track anime in one click, watch at ease" width="100%">

<p>
  <a href="LICENSE"><img src="https://img.shields.io/badge/license-GPL--3.0-e8578a?style=flat-square" alt="GPL-3.0"></a>
  <img src="https://img.shields.io/badge/platform-Windows%20%7C%20macOS%20%7C%20NAS-9fdcc4?style=flat-square" alt="Windows | macOS | NAS">
  <img src="https://img.shields.io/badge/Rust-Tauri%202-a9cdf2?style=flat-square&logo=tauri&logoColor=white" alt="Rust · Tauri 2">
  <img src="https://img.shields.io/badge/React-TypeScript-a9cdf2?style=flat-square&logo=react&logoColor=white" alt="React · TypeScript">
  <img src="https://img.shields.io/badge/BT-libtorrent-f6d49a?style=flat-square" alt="libtorrent">
  <img src="https://img.shields.io/badge/Docker-ready-a9cdf2?style=flat-square&logo=docker&logoColor=white" alt="Docker">
</p>

<p>
  <a href="README.md">简体中文</a> · <b>English</b>
</p>

<p>
  <a href="#quick-start">Quick start</a> ·
  <a href="#highlights">Features</a> ·
  <a href="#screenshots">Screenshots</a> ·
  <a href="docs/README.en.md">Docs</a> ·
  <a href="docs/guide/faq.en.md">FAQ</a> ·
  <a href="#disclaimer">Disclaimer</a>
</p>

</div>

**AniNest** (番栖) is an open-source, local-first anime tracker. Discovering shows, following them, downloading new episodes, organizing your library and playing them all happen in one app. The desktop edition runs on Windows and macOS; the server edition runs on a NAS or any Docker host and is used from a browser.

<p align="center"><img src="docs/images/workflow-en.webp" alt="Discover → Subscribe → Auto-download → Organize → Play" width="100%"></p>

> [!IMPORTANT]
> After installing, **you must finish the setup before AniNest is usable** (the first-run guide walks you through it):
> - **Sources (required)**: AniNest ships with no source site addresses, and it does not host or distribute any content. Paste your own source links in **Settings → Sources**; see [Source sites](docs/guide/sources.en.md).
> - **Fallback data source or proxy (required in mainland China)**: show information comes from Bangumi (bgm.tv), which cannot be reached directly from mainland China. Pick a fallback data source or enter a proxy in **Settings → Advanced → Network**; see [Network and fallback data sources](docs/guide/network.en.md).

## Highlights

- **Discover**: weekly airing schedule, this season and past seasons, search; data from Bangumi and bangumi-data.
- **One-click follow**: searches several sources at once and merges duplicates; checks titles and episode numbers so sequels, movies and same-name shows are never grabbed by mistake.
- **Smart release picking**: picks by subtitles and resolution automatically, or lets you pin a fansub group; supports fallback order, automatic upgrades, and switching sources when a download stalls.
- **Built-in download engine**: libtorrent inside, no separate download client; speed limits, seeding limits, downloads only the files you need.
- **Library organizing**: names files `Title (Year)/Season 01/Title - S01E01`, puts sequels in later seasons and spin-offs in Specials, uses hard links so nothing takes double space; Jellyfin / Emby / Plex recognize it as is.
- **Playback**: mpv window on desktop, right in the browser on the web edition; resume, auto-play next, skip openings and endings.
- **Notifications**: new episodes, missing episodes, failed downloads and more, pushed to system notifications, Telegram or Bark.
- **One UI everywhere**: English / Simplified Chinese, light / dark; in-app updates, and settings and follows can be exported to another device.

Full details: [Features](docs/guide/features.en.md).

## Screenshots

The UI also comes in English; the screenshots below show the Simplified Chinese UI.

<p align="center"><img src="docs/images/screenshot-discovery.webp" alt="Discover: this season, past seasons and search" width="100%"></p>

<table>
  <tr>
    <td width="50%"><img src="docs/images/screenshot-anime.webp" alt="Show page with releases"><p align="center"><sub>Show page: follow status, episode progress and the releases picked for you</sub></p></td>
    <td width="50%"><img src="docs/images/screenshot-schedule.webp" alt="Weekly airing schedule"><p align="center"><sub>Schedule: weekly airing calendar, optionally only the shows you follow</sub></p></td>
  </tr>
  <tr>
    <td width="50%"><img src="docs/images/screenshot-subscription.webp" alt="Following list"><p align="center"><sub>Following: every show you follow at a glance, check them all in one click</sub></p></td>
    <td width="50%"><img src="docs/images/screenshot-library.webp" alt="Library"><p align="center"><sub>Library: organized shows and disk usage, recently played first</sub></p></td>
  </tr>
</table>

## Quick start

<p align="center"><img src="docs/images/deploy.webp" alt="Windows and macOS desktop editions, NAS / Docker server edition" width="100%"></p>

| Platform | Edition | How |
| --- | --- | --- |
| Windows 10 / 11 | Desktop | Download `AniNest_<version>_x64-setup.exe` from [Releases](https://github.com/1010323691/AniNest/releases) and run it (mpv included). See [Windows desktop edition](docs/guide/windows.en.md) |
| macOS (Apple silicon) | Desktop | Download `AniNest_<version>_aarch64.dmg` from [Releases](https://github.com/1010323691/AniNest/releases) and drag it into Applications; install mpv for playback |
| NAS / Docker | Server | Run `docker compose up -d` in `deploy/`, then open `http://<host>:8686` in a browser. See [NAS / Docker deployment](docs/guide/deploy.en.md) |

On first launch a short guide helps you pick storage folders, add sources and test the network. Step-by-step instructions, macOS notes and building from source: [Getting started](docs/guide/getting-started.en.md).

## Documentation

| | |
| --- | --- |
| **Using** | [Getting started](docs/guide/getting-started.en.md) · [Features](docs/guide/features.en.md) · [Following and release selection](docs/guide/subscription.en.md) · [Library organization](docs/guide/library.en.md) · [Source sites](docs/guide/sources.en.md) · [Network](docs/guide/network.en.md) · [Data and backup](docs/guide/data.en.md) · [FAQ](docs/guide/faq.en.md) |
| **Deploying** | [NAS / Docker](docs/guide/deploy.en.md) · [Windows desktop edition](docs/guide/windows.en.md) |
| **Developing** (in Chinese) | [Development guide](docs/dev/development.md) · [Build and release](docs/dev/release.md) · [Roadmap](docs/dev/roadmap.md) · [Architecture decision records](docs/dev/adr/) |

All docs: [documentation home](docs/README.en.md).

## Disclaimer

- AniNest is a tool that runs locally. It **does not provide, host or distribute any video content**, and it has no built-in source site addresses. All content comes from third-party sites that users add themselves, and AniNest has no affiliation with those sites.
- You are responsible for making sure the sources you add and the content you download are legal, for following the laws of your country or region, and for respecting the rights of copyright holders. Please support official releases.
- Any consequences of using this software (including but not limited to copyright disputes, data loss, and device or network problems) are borne by the user; the developers accept no liability.
- Show information comes from Bangumi's public API; copyright belongs to the original authors and rights holders.
- Air times, end dates, translated titles and other supplementary data come from [bangumi-data](https://github.com/bangumi-data/bangumi-data) (CC BY 4.0), filtered and cross-checked against Bangumi before use; opening and ending times come from [AniSkip](https://api.aniskip.com).
- This software is provided "as is", without warranty of any kind, express or implied; see sections 15 and 16 of the GPL-3.0.

**Privacy:** AniNest collects no user data and has no telemetry. It only contacts public services for show information and updates, the sources you add yourself, and the notification channels you configure. Full list: [Network and fallback data sources](docs/guide/network.en.md#which-addresses-aninest-contacts).

## Acknowledgements

| Project | Used for |
| --- | --- |
| [libtorrent-rasterbar](https://github.com/arvidn/libtorrent) | BT download engine |
| [mpv](https://mpv.io/) | Desktop player (including [FFmpeg](https://ffmpeg.org/) and [libass](https://github.com/libass/libass)) |
| [Tauri](https://tauri.app/) | Desktop app framework |
| [Bangumi](https://bgm.tv/) | Show information API |
| [bangumi-data](https://github.com/bangumi-data/bangumi-data) | Air times, end dates, translated titles and other supplementary data (CC BY 4.0) |
| [AniSkip](https://api.aniskip.com) | Opening and ending times |

And many other open-source libraries such as Tokio, axum, SQLx, React and Vite. Full license texts for third-party components ship with the installers and the Docker image; see [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md).

## License

AniNest is released under the [GNU General Public License v3.0 (GPL-3.0-only)](LICENSE): you may use, modify and redistribute it freely; if you distribute a modified version, it must also be open source under GPL-3.0 and keep the copyright and license notices. Third-party components shipped with the app follow their own licenses.

<p align="center"><sub>Made with ❤ for anime fans · The mascot "Xiaochao" and the README artwork were made for this project</sub></p>
