# Features

[简体中文](features.md) · **English**

AniNest puts "discover → follow → download → organize → play" in a single app. This page walks through each module; some modules have their own dedicated docs.

## Discovering shows

- **Schedule**: a weekly airing calendar showing air times in your local time, marking shows updated today, with an option to show only followed shows.
- **Discover**: this season's new shows, browsing past seasons, and search by title.
- **Anime details**: synopsis, episode list, follow status, download and watch progress, and the automatically selected releases.
- **Data sources**: show information comes from [Bangumi](https://bgm.tv/); air times, end dates and translated titles are supplemented by [bangumi-data](https://github.com/bangumi-data/bangumi-data). In mainland China you need a fallback data source or a proxy; see [Network and fallback data sources](network.en.md).
- **Web anime (WEB)**: Bangumi's WEB entries (mostly Western animation and children's shows) are hidden by default. If you need to follow shows that premiere online, turn them on in "Settings → Advanced → Network"; once enabled they appear only in search results.

## Following

After you click "Follow", AniNest checks for new episodes on a schedule: more often in the hours after an episode airs, less often for shows that haven't started or have finished. You can also use "Check all" in My Anime or "Check now" in the follow menu on the details page.

- Searches all the source sites you added at once and merges the results without duplicates; Traditional Chinese titles and aliases are recognized as the same show.
- Releases found by keyword are checked against the show title and episode range, so sequels, movies and same-name shows aren't downloaded by mistake; uncertain ones are only listed for you to decide.
- When a sequel is released with absolute episode numbers (e.g. season 2 labeled "13"), they are converted to this season's episode numbers automatically; if that can't be worked out, the episode is marked "Episode number pending" for you to choose.
- Followed shows and local anime share the "My Anime" page. Cards show download and watch progress, such as “Got 9/11 · 9 unwatched”. The page supports search, sorting and filters for Airing, Unfinished, Finished, Unmatched, Missing, Error and Archived.
- Per show you can set the fansub group, include / exclude words (regex supported), search keyword, custom RSS, episode offset, the episode to start from, and episodes to skip.
- Episodes with no matching release two days after airing show as "Missing"; finished shows can be archived; the subscription list can be imported and exported in Settings.
- Unfollowing also deletes the show's download tasks, downloaded files and library directory (you are asked to confirm first); to just stop updates, use "Pause" or "Archive".

See [Following and release selection](subscription.en.md).

## Release selection and source switching

- **Two selection modes**: "Automatic" chooses by Simplified/Traditional subtitles, resolution and revised release (v2); when those are equal it sticks with the same fansub group, then picks the smallest file. "Pick a group" lists each fansub group's releases before you follow so you can choose, and only that release is downloaded afterward.
- **Wait for better releases**: after a new episode appears, candidates are collected for a while before choosing (default 60 minutes, adjustable).
- **Fallback order**: when the preferred release isn't available, other resolutions or subtitles are used in the order you set (e.g. without 1080P, use 720P then 4K; without Simplified Chinese, use Traditional Chinese or raw (no subtitles)); once the preferred release appears, it switches back automatically.
- **Auto-upgrade**: when a clearly better release from another fansub group appears for an episode you haven't watched within a week, it is replaced automatically and the old file goes to the trash.
- **Stall switching**: when a download stalls (by default, less than 20% progress in 10 minutes), another release of the same episode matching your preferences is added and downloaded in parallel; whichever finishes first is kept. Each episode switches only once. Bad torrents are cleaned up automatically and replaced with another release.

See [Following and release selection](subscription.en.md#selection-rules).

## Downloads

A built-in libtorrent download engine means no separate download software is needed.

- Speed limits, concurrent downloads, proxy, and BT listening port (faster with router port forwarding; the Downloads page shows whether the port is reachable from the internet and the UPnP mapping result).
- Seeding: set a seed ratio and seeding time limit; seeding stops once reached, and the download copy already organized into the library can be deleted.
- Download only the files you need: batches skip episodes already in the library, as well as extras such as NCOP, NCED, CM and PV.
- Tasks with no speed for a long time give up their download slot automatically (shown as "Waiting for peers") and keep looking for peers in the background; they rejoin the queue once they have speed.
- Tasks show seeders / connections, tracker status and share ratio; a single episode can be "Reset import" to match releases again.

These options are in "Settings → Advanced → Downloads".

## Library organization

After downloading, episodes are organized automatically as `番名 (年份)/Season 01/番名 - S01E01` (show title (year)/Season 01/show title - S01E01): sequels go into `Season 02` and so on inside the same show directory, movies and OVAs go into `Specials`, hard links are preferred so no double space is used, and `tvshow.nfo` and `.plexmatch` are written so Jellyfin, Emby and Plex recognize them directly. The library supports filtering and sorting, marking as watched, manually matching shows, and importing existing folders.

See [Library organization](library.en.md).

## Online mode

Switch to online mode in Settings → Current mode: follows are recorded without downloading, episodes without files can be streamed from a release you choose, and library files still play locally. See [Online mode](online.en.md).

## Playback

- **Built-in player** (all editions): plays right inside the app with resume playback and auto-play next episode, external and MKV embedded subtitles (ASS styled subtitles rendered with libass), and theater, web full-screen and mini-player layouts.
- **When the desktop app uses mpv instead**: with upscaling or interpolation on, and automatically when the built-in player can't decode a file (often HEVC, or DTS / TrueHD audio in MKV). macOS's WebView can't open MKV files, so the built-in player repackages them into HLS on the fly (no re-encoding, so almost no CPU). In the mpv window, `s` takes a screenshot and `>` / `<` switches episodes. The Windows and macOS (15 or later) installers bundle mpv.
- **Web**: for codecs the browser doesn't support, you can copy a signed playback link and open it in VLC, mpv or Infuse.
- **Skip intros and outros**: timestamps come from the community database [AniSkip](https://api.aniskip.com). When found, a skip button appears at the intro and outro, or turn on automatic skipping in "Settings → Advanced → Playback"; some shows have no data, in which case nothing is shown.
- **Video enhancement (desktop Local Mode)**: in "Settings → Advanced → Video enhancement" you can enable **FSR upscaling** and/or **2× RIFE frame interpolation** (Vulkan on Windows, VapourSynth + CoreML on Apple silicon macOS 15+; runtime downloaded on demand). Playback automatically hands off to mpv when either option is enabled.
- "Settings → Advanced → Playback" also lets you turn off auto-play next episode, resume playback and hardware decoding (desktop Local Mode only).

## Desktop dual run modes (Local / Remote)

The Windows and macOS desktop editions support two strictly isolated run modes (chosen on first launch and switchable anytime in "Settings → Run Mode & Remote Server"; existing users keep Local Mode on upgrade):

- **Local Standalone Mode**: runs the local download engine, scheduler, library and mpv independently. The backend blocks network/NAS mounts (SMB/NFS/UNC) and symlinks pointing to them so local mode never shares a business storage directory with a server.
- **Remote Client Mode**: starts no local download engine or business database; connects to your NAS / Docker server over HTTP/HTTPS and SSE to share one library across devices. Session tokens are stored securely in the OS keychain, client logs and cache live under `<data_dir>/remote/`, and connection errors never fall back to Local Mode automatically.
- **Independent updates**: in Remote Mode, "About" and the sidebar updater manage the desktop client itself, while "Settings → Run Mode & Remote Server" shows the remote server version and lets you check or trigger Docker server updates separately.

## Notifications

Configure where notifications go in "Settings → Advanced → Notifications"; every channel has a "Test" button. Which events to be notified about (all on by default) is right below, under "Notification events".

| Event | When |
| --- | --- |
| New episode added | A new episode finished downloading and was organized into the library |
| Download failed | Retries exhausted, the download engine reported an error, or a bad torrent with no replacement release available yet |
| Low disk space | The disk holding the download directory is too full for new tasks to start (at most once every 6 hours) |
| Missing episodes | Same as "N missing" on My Anime cards; each episode is notified only once |
| A new version is available | Each version is notified only once; the server edition notifies even if nobody opens the web page |

| Channel | Description |
| --- | --- |
| System notifications | Windows Notification Center / macOS notifications (desktop edition) |
| Telegram | Pushes to a private chat or group via a bot; a self-hosted Bot API URL can be entered |
| Bark | iOS push notifications, self-hosted servers supported |

Channel credentials are stored in the system credential store (in a file in the data directory for the server edition), not in the database, and the interface shows them masked.

## Interface and system

- Simplified Chinese / English; light / dark / follow system.
- The desktop edition supports launching at login and running in the background from the tray.
- The web edition has an access password (set on first open); after 5 failed logins, that IP is locked out for 15 minutes.
- "Settings → Advanced → Data & diagnostics" lets you export and import settings, the following list and watch progress (interchangeable between desktop and NAS editions), and export anonymized diagnostics; see [Data and backup](data.en.md).
