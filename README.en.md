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
  <a href="docs/guide/deploy.en.md"><img src="https://img.shields.io/badge/Docker-amd64-a9cdf2?style=flat-square" height="18" alt="Docker amd64"></a>
  <a href="docs/guide/android.en.md"><img src="https://img.shields.io/badge/Android-arm64-a9cdf2?style=flat-square" height="18" alt="Android arm64"></a>
</p>

<p>
  <a href="README.md">简体中文</a> · <b>English</b>
</p>

<p>
  <a href="https://github.com/1010323691/AniNest/releases/latest">Downloads</a> ·
  <a href="#quick-start">Quick start</a> ·
  <a href="docs/guide/online.en.md">Streaming</a> ·
  <a href="docs/guide/deploy.en.md">Deployment</a> ·
  <a href="docs/guide/faq.en.md">FAQ</a>
</p>

</div>

**AniNest (番栖)** is an open-source app for following and watching anime on Windows, macOS, Android and NAS devices running Docker.

## Choose how to watch

**[Online mode](docs/guide/online.en.md)** lets you watch an episode on demand. Compare subtitles, resolution and download speeds, then start streaming. AniNest can prebuffer the next episode and keep your place when you switch sources.

**[Library mode](docs/guide/subscription.en.md)** keeps your collection up to date. Choose folders and release preferences, then follow a show. AniNest downloads new and missing episodes, sorts them by series and season, and files movies separately.

The standalone Android app supports Online mode only and keeps progress on your phone. Desktop clients and browsers connected to the same NAS share progress.

<details>
<summary>Compare features, storage and platform support</summary>

| Feature | Online | Library |
| --- | --- | --- |
| Discover and follow | ✓ | ✓ |
| Pick a source and stream per episode | ✓ | — |
| Auto-download new and missing episodes | — | ✓ |
| Auto-sort files | — | ✓ |
| Play existing library files | First choice | ✓ |
| Prepare new files for media servers | — | ✓ |
| Storage | Cache | Download and library folders |
| Android app | ✓ | — |

</details>

## Highlights

- **Find and follow shows.** Browse by season, check the airing calendar or search by title. In My Anime, set episode ranges and check for gaps.
- **Choose releases.** Filter by group, subtitles and resolution. Set fallback preferences, upgrade releases automatically and switch sources if a download stalls.
- **Manage downloads.** The built-in libtorrent engine supports speed and seeding limits. [Hard links](docs/guide/library.en.md) save space on the same filesystem.
- **Resume playback.** Subtitle and audio tracks, intro skipping and desktop video enhancements depend on the [platform and source](docs/guide/online.en.md#platform-limits).

## Quick start

> Since [v1.2.1](https://github.com/1010323691/AniNest/releases/tag/v1.2.1), you can sign in to an AniNest account on every platform, including the NAS / Docker web app. Shows and watch progress sync across devices and servers, and you see more danmaku. Synced shows never download on their own; you choose what to download. Everything that worked before still works without an account.

- **[Windows](docs/guide/windows.en.md)** — Windows 10 / 11 x64. Get the `-setup.exe` installer and run locally or connect to a NAS.
- **[macOS](docs/guide/getting-started.en.md#installation)** — Apple silicon. Get the `.dmg` and run locally or connect to a NAS.
- **[Android](docs/guide/android.en.md)** — ARM64, Android 8.0+. Standalone streaming.
- **[NAS / Docker](docs/guide/deploy.en.md)** — Use the [Docker image](https://github.com/1010323691/AniNest/pkgs/container/aninest) to centralize downloads and share server data across browsers and desktop clients.

Download the desktop app or Android APK from [Releases](https://github.com/1010323691/AniNest/releases/latest). During [desktop setup](docs/guide/getting-started.en.md#first-launch-setup), run locally or connect to a NAS. For remote playback, update the desktop app and Docker server together.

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
- Air times, end dates, translated titles and other supplementary data come from [bangumi-data](https://github.com/bangumi-data/bangumi-data) (CC BY 4.0), filtered and cross-checked against Bangumi before use; opening and ending times come from [AniSkip](https://api.aniskip.com); danmaku comments come from the [dandanplay open danmaku network](https://www.dandanplay.com/); banner images in the mobile Discover carousel come from [AniList](https://anilist.co/).
- This software is provided "as is", without warranty of any kind, express or implied; see sections 15 and 16 of the GPL-3.0.

</details>

**Privacy and data usage** · Builds connected to the AniNest cloud service ask it for an episode's danmaku during playback only after you sign in under Settings, and check in every 2 minutes while the app is in the foreground with only an anonymous device ID, platform and version, to count online users. Once you sign in, the service stores your email, nickname and the danmaku you post (visible to other viewers), counts how many times a day you load danmaku (a number only, not which shows), and syncs your shows, their settings and per-episode progress (only you can retrieve them; you can turn this off on the account page; custom RSS addresses and release sites are never uploaded). There is no other telemetry; set `ANINEST_CLOUD_URL` to an empty value to turn the cloud service off entirely. BT speed tests, prebuffering and playback cache data and may upload verified pieces to peers. When a self-hosted server has danmaku credentials configured, playing a followed episode queries api.dandanplay.net for danmaku, sending only the Bangumi entry ID and dandanplay episode ID. The mobile Discover page asks graphql.anilist.co for carousel banners by MAL ID. Review [network usage](docs/guide/sources.en.md#probing-and-data-usage) before using metered data.

## Acknowledgements

- **[libtorrent-rasterbar](https://github.com/arvidn/libtorrent)** — BT download engine
- **[mpv](https://mpv.io/)** — Desktop player (including [FFmpeg](https://ffmpeg.org/) and [libass](https://github.com/libass/libass))
- **[AndroidX Media3](https://github.com/androidx/media)** — Android playback with the FFmpeg audio decoder extension
- **[Tauri](https://tauri.app/)** — Desktop and Android app framework
- **[Bangumi](https://bgm.tv/)** — Show information API
- **[bangumi-data](https://github.com/bangumi-data/bangumi-data)** — Air times, end dates, translated titles and other supplementary data (CC BY 4.0)
- **[AniSkip](https://api.aniskip.com)** — Opening and ending times
- **[dandanplay open danmaku network](https://www.dandanplay.com/)** — Danmaku comments
- **[AniList](https://anilist.co/)** — Discover carousel banners

And many other open-source libraries such as Tokio, axum, SQLx, React and Vite. Full license texts for third-party components ship with the installers and the Docker image; see [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md).

## License

AniNest is released under the [GNU General Public License v3.0 (GPL-3.0-only)](LICENSE): you may use, modify and redistribute it freely; if you distribute a modified version, it must also be open source under GPL-3.0 and keep the copyright and license notices. Third-party components shipped with the app follow their own licenses.

<p align="center"><img src="docs/images/mascot-wave.webp" alt="The mascot Fanqi" width="240"></p>

<p align="center"><sub>Made with ❤ for anime fans · The mascot "Fanqi" and the README artwork were made for this project</sub></p>
