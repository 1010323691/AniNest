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
  <a href="#first-run-setup-required">First-run setup</a> ·
  <a href="#features">Features</a> ·
  <a href="#screenshots">Screenshots</a> ·
  <a href="#where-settings-and-data-are-stored">Data location</a> ·
  <a href="docs/deploy.md">Deployment</a> ·
  <a href="docs/roadmap.md">Roadmap</a> ·
  <a href="#disclaimer">Disclaimer</a>
</p>

</div>

**AniNest** (番栖) is an open-source, local-first anime tracker. Discovering shows, following them, downloading new episodes, organizing your library and playing them all happen in one app. The desktop edition runs on Windows and macOS; the server edition runs on a NAS or any Docker host and is used from a browser.

<p align="center"><img src="docs/images/workflow-en.webp" alt="Discover → Subscribe → Auto-download → Organize → Play" width="100%"></p>

> [!IMPORTANT]
> After installing, **you must finish the setup before AniNest is usable**. See [First-run setup](#first-run-setup-required):
> - **Sources (required)**: AniNest **ships with no source site addresses**, and it does not host or distribute any content. Without a source you can browse shows, but nothing will ever be downloaded. Paste your own source links in **Settings → Sources**; see [Sources](#sources).
> - **Fallback data source or proxy (required in mainland China)**: show information comes from Bangumi (bgm.tv), which cannot be reached directly from mainland China. Without one of these, Discover, Schedule and show pages will not load. Pick a fallback data source or enter a proxy in **Settings → Advanced → Network**; see [Fallback data source](#fallback-data-source).

> [!NOTE]
> The project is under active development. Discovering, following, automatic downloading and library organizing work today. The Windows desktop edition has been built, installed and tested for playback on Windows 11; hardware decoding, HDR and more still need real-world testing. See the [roadmap](docs/roadmap.md) (in Chinese).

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

## Features

| | |
| --- | --- |
| **Discover** | Weekly airing schedule (air times in your local time, shows updated today are marked), this season and past seasons, search by title. Show data comes from Bangumi; exact air times and end dates come from bangumi-data |
| **Follow in one click** | New episodes are checked automatically: more often in the hours after airing, less often for shows not yet airing or already finished. Searches every source you added, merges and deduplicates results, and recognizes Traditional Chinese titles and aliases as the same show |
| **Smart release picking** | Chooses by subtitle language (Simplified / Traditional), resolution and fixed releases (v2). When equal, it sticks with the same fansub group, then the smallest file. One release per episode; after a new episode appears it waits a little to collect candidates before choosing |
| **No wrong downloads** | Keyword results are checked against the show title and episode range, so sequels, movies and shows with the same name are not downloaded by mistake. Anything uncertain is only listed for you to decide |
| **Sequel episode numbering** | Releases that use absolute numbering (for example season 2 labelled "13") are mapped to episode 1 of the current season |
| **Automatic upgrades and source switching** | Unwatched episodes from the past week are replaced when a better release appears. When a download stalls (by default, less than 20% progress in 10 minutes), it also starts another release of the same episode alongside it, only to a release matching your preferences and at most once per episode; both sources show as one entry and whichever finishes first is kept. Broken torrents are cleaned up and replaced automatically |
| **Built-in download engine** | libtorrent is built in, so no separate download client is needed. Supports speed limits, concurrent downloads, seeding and proxies |
| **Library organizing** | Files are named `Title (Year)/Season 01/Title - S01E01`; sequels go into the same folder as the first season, as `Season 02`, `Season 03` and so on (folder names never carry "Season 2"; the later cours of a split season stay in that season and continue its episode numbers), and movies, OVAs and other spin-off releases go into that folder's `Specials`, hard links are used when possible so files are not stored twice, and Jellyfin, Emby and Plex recognize them directly. Each show folder gets a `tvshow.nfo` (Bangumi subject ID, plus TMDB ID when certain) and a `.plexmatch`, so media servers match by ID. Existing folders can be imported in place |
| **Playback** | The desktop edition plays in a separate mpv window (hardware decoding, resume, auto-play next). The web edition plays in the browser; for unsupported codecs, copy the link into VLC, mpv or Infuse |
| **One UI, three platforms** | Simplified Chinese / English, light / dark theme. The desktop edition can start at login and live in the tray; the web edition supports an access password |

Organized library example (folder names use the show's Chinese title from Bangumi):

```text
Anime/
├── 葬送的芙莉莲 (2023)/
│   ├── Season 01/
│   │   ├── 葬送的芙莉莲 - S01E01.mkv
│   │   └── 葬送的芙莉莲 - S01E02.mkv
│   └── Season 02/
│       └── 葬送的芙莉莲 - S02E01.mkv
└── 学生会也有洞！ (2026)/
    └── Season 01/
        └── 学生会也有洞！ - S01E08.mkv
```

```text
[SomeGroup] Sousou no Frieren S2 - 29 [1080p][CHS].mkv
                  ↓ sequel numbering + consistent naming
葬送的芙莉莲 (2023)/Season 02/葬送的芙莉莲 - S02E01.mkv
```

## Quick start

<p align="center"><img src="docs/images/deploy.webp" alt="Windows and macOS desktop editions, NAS / Docker server edition" width="100%"></p>

| Platform | Edition | How |
| --- | --- | --- |
| Windows | Desktop | Download `AniNest_<version>_x64-setup.exe` from [Releases](https://github.com/1010323691/AniNest/releases) and run it. See [Windows deployment](docs/windows.md) (in Chinese) |
| macOS (Apple silicon) | Desktop | Download `AniNest_<version>_aarch64.dmg` from [Releases](https://github.com/1010323691/AniNest/releases) and drag it into Applications |
| NAS / Docker | Server | `docker compose up -d` (image `ghcr.io/1010323691/aninest`, updates itself), then open `http://<host>:8686` in a browser |

Every package comes with a `.sha256` checksum file. You can also build from source: the desktop edition needs [Node.js](https://nodejs.org/) 20+, [Rust](https://rustup.rs/) 1.85+ and the [Tauri 2 prerequisites](https://v2.tauri.app/start/prerequisites/); Docker deployment only needs Docker.

<details open>
<summary><b>NAS / Docker (recommended for an always-on machine)</b></summary>

Works on UGREEN, Synology, QNAP and other NAS devices, or any computer with Docker.

```bash
git clone https://github.com/1010323691/AniNest.git && cd AniNest/deploy
cp .env.example .env    # adjust ports, access password and media folder as needed
docker compose up -d
```

The image is pulled from GHCR (linux/amd64). The bundled updater checks for a new version every 6 hours and updates automatically, keeping your data. All three editions update themselves: the desktop app shows a dialog when a new version is out and installs it in one click. For how to lay out the media folder, building from source, working with Jellyfin and other media servers, and running without Docker, see [Deployment](docs/deploy.md) (in Chinese).

> [!WARNING]
> If you need access from outside your network, always set `PASSWORD` in `.env`, and prefer a VPN or reverse proxy. Do not expose the port directly to the internet.

</details>

<details>
<summary><b>Windows desktop (build from source)</b></summary>

Requires Visual Studio 2022 Build Tools (with "Desktop development with C++"), Rust, Node.js, Git for Windows and 7-Zip (winget commands are in [Windows deployment](docs/windows.md#1-一次性准备)). In PowerShell:

```powershell
git clone https://github.com/1010323691/AniNest.git AniNest; cd AniNest
npm run build:win
```

One command fetches dependencies, bundles mpv, runs the checks, builds the installer and verifies the output. The installer is in `src-tauri/target/release/bundle/nsis/` and installs on machines without any runtime pre-installed. Configuration and troubleshooting after installing: [Windows deployment](docs/windows.md).

</details>

<details>
<summary><b>macOS desktop (build from source)</b></summary>

```bash
git clone https://github.com/1010323691/AniNest.git && cd AniNest
npm ci
bash scripts/fetch-deps.sh
npx tauri build --bundles app,dmg --config src-tauri/tauri.release.conf.json
```

The disk image is in `src-tauri/target/release/bundle/dmg/`. The app is not signed (the one on Releases is not either); if macOS blocks it on first launch, right-click the app and choose **Open**. Playback needs mpv: download mpv.app from the mpv website and drag it into Applications, or run `brew install mpv`.

</details>

## First-run setup (required)

AniNest ships with no content sources. Finish these steps before using it:

| Step | Where | Required? | What happens if you skip it |
| --- | --- | --- | --- |
| 1. Check where files go | Settings → Storage | Recommended | Defaults to `AniNest/Downloads` (downloads) and `AniNest/Anime` (library) under your system Videos folder. In the server edition, `MEDIA_DIR` in `.env` decides |
| 2. Add sources | Settings → Sources | **Required** | You can only browse shows. Followed shows never find or download anything. See [Sources](#sources) |
| 3. Configure network | Settings → Advanced → Network | **Required in mainland China** | Bangumi cannot be reached, so Discover, Schedule and show pages do not load. Pick a fallback data source or enter a proxy; see [Fallback data source](#fallback-data-source) |
| 4. Start following | Discover | — | Find a show and click **Follow**. Checking, downloading and organizing then happen automatically |

All settings are saved automatically in the local data folder; see [Where settings and data are stored](#where-settings-and-data-are-stored).

## Sources

AniNest has no built-in sources. Paste a link in **Settings → Sources** to add one; the format is detected automatically and a test search is run:

- A link to the site's home page or any page on it: the site's RSS search format is detected automatically.
- An RSS link you got from searching on the site: recognized by its format, keeping the filter parameters in your link.

Sources are stored in your local data folder and are never distributed with the code. These sites are currently recognized automatically (**names only — find the addresses yourself**):

| Name | How it subscribes |
| --- | --- |
| 蜜柑计划 (Mikan Project) | Finds the show page on the site and matches it to the Bangumi subject, then subscribes to that show's RSS. The most accurate (usually not reachable from mainland China) |
| 动漫花园 (DMHY) | Keyword search, plus a second search with the search terms collected by bangumi-data |
| 萌番组 | Keyword search |
| 爱恋动漫 | Keyword search |
| 末日动漫 | Keyword search, plus a second search with the search terms collected by bangumi-data |
| ACG.RIP | Keyword search |
| AniBT | Keyword search; entries carry a Bangumi ID, so the show is matched exactly |
| Nyaa | Keyword search, plus a second search with the original Japanese title |

Other sites work too if they offer either RSS format above. If a site is not recognized, you can enter a custom RSS address for a single followed show.

Keyword results are checked against the show title before anything is downloaded automatically: Traditional and Simplified Chinese spellings count as the same, and the show's aliases (from Bangumi and from bangumi-data's Chinese and English titles) count too. When the Traditional title uses different characters from the Simplified one, a second search is run. Sequels only match aliases that include a season number, so earlier seasons are never taken for the current one.

## Fallback data source

Show information and covers come from Bangumi (`api.bgm.tv`, `lain.bgm.tv`), which cannot be reached directly from mainland China. Without a proxy, choose one option under **Settings → Advanced → Network → Fallback data source**:

| Option | Description |
| --- | --- |
| None (default) | Official servers only. For when Bangumi is reachable directly or you have set a proxy |
| bgm.lat | Third-party reverse proxy (API `api.bgm.lat`, images `lain.bgm.lat`) |
| AniBT | Third-party reverse proxy (API `bgmapi.anibt.net`, images `bgmimg.anibt.net`) |
| Custom | Enter the API and image addresses of your own reverse proxy. The image address must use https and match the image host your proxy returns; leave it empty to load images from the official host |

How it works:

- **The official server is always tried first.** Only when it cannot be reached or times out does AniNest switch to the fallback, and for the next 30 minutes it goes to the fallback directly instead of waiting for the official server to time out each time. Temporary official errors (429, 5xx) use the fallback for that one request only. A 4xx from the official server means the request itself is wrong, so it is not retried elsewhere.
- **Covers follow.** Once a cover fails on the official host but loads from the fallback, covers come from the fallback first for the rest of the session.
- **Public data only.** The fallback is only used to read public show information and covers; no account information is sent. Third-party proxies are run by others and may stop working at any time; if one fails, switch to another or use a proxy.

If you have a working proxy, entering it on the same page (`http`, `https` and `socks5` are supported, for example `http://127.0.0.1:7890`) is more reliable, and it applies to downloads as well.

## Where settings and data are stored

All settings (including sources, the fallback data source and the proxy address), followed shows, download tasks and the network cache are kept in the local **data folder** and never uploaded anywhere:

| Platform | Data folder |
| --- | --- |
| Windows | `%LOCALAPPDATA%\AniNest\` (that is `C:\Users\<user>\AppData\Local\AniNest\`) |
| macOS | `~/Library/Application Support/AniNest/` |
| NAS / Docker | `/config` inside the container, mapped to `CONFIG_DIR` in `.env` on the host (default `deploy/config/`) |

Set the `ANINEST_DATA_DIR` environment variable to use another folder (portable mode). In the desktop edition, **Settings → Advanced → Diagnostics** opens the data folder and the log folder directly.

| Folder / file | Contents |
| --- | --- |
| `database/aninest.db` | SQLite database: all settings (including sources and the fallback data source), followed shows, episodes, download tasks, watch progress, network cache |
| `logs/` | Logs, useful for troubleshooting |
| `runtime/` | Download engine torrents and resume data (`torrents/`), player runtime files (`mpv/`) |
| `config/` | The server edition's proxy password (`proxy-password`, readable only by its owner); empty on desktop |

- **The proxy password** is never written to the database: it is kept in Windows Credential Manager or the macOS Keychain (entry named AniNest), and in `config/proxy-password` above for the server edition.
- **Video files** are not in the data folder; they are in the download folder and save location chosen under **Settings → Storage**.
- **Backup and migration**: quit AniNest and copy the whole data folder. On a new computer, put it back in the same place (or point `ANINEST_DATA_DIR` at it). Uninstalling does not delete the data folder; delete it by hand if you want everything gone (for Windows see [Uninstall](docs/windows.md#卸载), in Chinese).

## Development

```bash
npm install
bash scripts/fetch-deps.sh   # fetch the download engine sources (libtorrent + Boost headers, pinned and verified)
npm run tauri dev
```

It also builds and runs without the engine sources; downloads then show "download engine not ready".

| Command | Description |
| --- | --- |
| `npm run tauri dev` | Start the desktop app (development mode) |
| `npm run dev` | Preview the UI in a browser only (mock data) |
| `npm run typecheck` | TypeScript type check |
| `npm run build:win` | One-step Windows packaging: dependencies, bundled mpv, checks, NSIS installer and output verification (see [Windows deployment](docs/windows.md#2-一键打包)) |
| `cargo test --manifest-path src-tauri/Cargo.toml` | Rust tests |

| Environment variable | Purpose |
| --- | --- |
| `ANINEST_DATA_DIR` | App data folder (default `%LOCALAPPDATA%\AniNest` on Windows) |
| `ANINEST_MPV_BIN` | mpv executable to use during development |
| `ANINEST_THIRD_PARTY` | Engine source folder at build time (default `third-party/`) |

Server edition environment variables are in [Deployment](docs/deploy.md). More docs (in Chinese): [Windows deployment](docs/windows.md) · [Roadmap](docs/roadmap.md) · [Architecture decision records](docs/adr/) · [Local build and release](docs/release.md)

## Disclaimer

- AniNest is a tool that runs locally. It **does not provide, host or distribute any video content**, and it has no built-in source site addresses. All content comes from third-party sites that users add themselves, and AniNest has no affiliation with those sites.
- You are responsible for making sure the sources you add and the content you download are legal, for following the laws of your country or region, and for respecting the rights of copyright holders. Please support official releases.
- Any consequences of using this software (including but not limited to copyright disputes, data loss, and device or network problems) are borne by the user; the developers accept no liability.
- Show information comes from Bangumi's public API; copyright belongs to the original authors and rights holders.
- Air times, end dates, translated titles and other supplementary data come from [bangumi-data](https://github.com/bangumi-data/bangumi-data) (CC BY 4.0), filtered and cross-checked against Bangumi before use.
- This software is provided "as is", without warranty of any kind, express or implied; see sections 15 and 16 of the GPL-3.0.

**Privacy:** AniNest collects no user data and has no telemetry. It only contacts Bangumi, the bangumi-data files (fetched through jsDelivr or GitHub, without any personal information), the sources you add yourself, and the fallback data source you enable (only to read public show information and covers).

## Acknowledgements

AniNest is built on these open-source projects and public services. Thanks to their authors and communities:

| Project | Used for |
| --- | --- |
| [libtorrent-rasterbar](https://github.com/arvidn/libtorrent) | BT download engine |
| [mpv](https://mpv.io/) | Desktop player (including [FFmpeg](https://ffmpeg.org/) and [libass](https://github.com/libass/libass)) |
| [Tauri](https://tauri.app/) | Desktop app framework |
| [Bangumi](https://bgm.tv/) | Show information API |
| [bangumi-data](https://github.com/bangumi-data/bangumi-data) | Air times, end dates, translated titles and other supplementary data (CC BY 4.0) |

And many other open-source libraries such as Tokio, axum, SQLx, React and Vite. Full license texts for all third-party components are generated at build time (`npm run licenses`) and shipped with the installers and the Docker image; see [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md) for the component list.

## License

AniNest is released under the [GNU General Public License v3.0 (GPL-3.0-only)](LICENSE): you may use, modify and redistribute it freely; if you distribute a modified version, it must also be open source under GPL-3.0 and keep the copyright and license notices. Third-party components shipped with the app follow their own licenses.

<p align="center"><sub>Made with ❤ for anime fans · The mascot "Xiaochao" and the README artwork were made for this project</sub></p>
