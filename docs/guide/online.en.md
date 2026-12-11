# Online mode

[简体中文](online.md) · **English**

AniNest has two modes, switched in Settings → Current mode. Every client (desktop, web, remote) can switch at any time; follows, subscription settings and watch progress are shared between modes.

| | Library mode (default) | Online mode |
| --- | --- | --- |
| Following | Picks releases, downloads and organizes them | Records the follow only; nothing is downloaded automatically |
| Watching | Plays files in your library | Library files play locally; episodes without files can be streamed from a release you choose |
| Storage | Needs library and download folders | Not needed; the stream cache lives in the app cache folder |

## Streaming

On an anime page, click an aired episode that isn't downloaded (tap the episode card on phones). AniNest lists every release on your enabled sites and this anime's custom RSS feed that matches the episode — group, resolution, subtitles, size and source — with the recommended one first. Nothing is fetched until you pick one.

- **Local first**: if the episode is already in your library it plays the local file without querying sites or starting a torrent, including when it arrives while you are choosing.
- **Batches**: the episode's file is found by name; when no single file matches, the files are listed for you to choose.
- **Buffering**: torrent info first, then the beginning and index of the file; playback starts once it can play. Short gaps wait and reconnect in place; long stalls offer retry or another source.
- **Change source / next episode**: the position is kept when switching source; the next episode is checked locally first and otherwise opens the source picker.
- **Progress**: local playback, streaming and mpv share one progress per episode. Follows with only online progress appear under Continue watching. Watching without following never creates a follow.

## When switching modes

- To online: running downloads are paused (not deleted); nothing is queued, picked, upgraded or re-sourced automatically. Unfollowing only removes the subscription.
- Back to library: paused tasks resume and missed episodes are filled in as usual. If folders aren't confirmed or available (e.g. the media folder isn't mounted in Docker), automatic downloads stay paused and Settings says why.
- Long series (over 25 episodes) whose download range wasn't confirmed don't back-fill all old episodes automatically.

## Platform limits

| Case | Behavior |
| --- | --- |
| MKV on macOS player / Safari | WebKit can't play MKV and a partial file can't be remuxed: desktop (local) hands off to mpv; web and remote clients suggest an MP4 release |
| Codecs the browser can't decode | Desktop (local) hands off to mpv; otherwise suggests another source |
| Upscaling or interpolation enabled | Desktop (local) streams through mpv |
| Embedded subtitles, Dolby audio transcoding | Not available while streaming (needs the whole file); external subtitles named like the video (ASS / SRT / VTT) work |

## Cache

The stream cache is under `online-stream` in the app cache folder, capped at 20 GB while keeping at least 2 GB free on disk. Caches idle for 24 hours are removed; anything playing is kept. Streaming shares the speed limits in Settings and gets priority while active.
