# Streaming and player compatibility

[简体中文](online.md) · **English** · [All guides](../README.en.md)

[Select an episode](#streaming) · [Switch modes](#when-switching-modes) · [Compatibility](#platform-limits) · [Sound and subtitles](#missing-sound-or-subtitles) · [Danmaku](#danmaku) · [Cache](#cache)

For library files jump to [platform limits](#platform-limits). Use Settings → Watch mode on desktop or web. Switching affects all clients of that host and keeps its follows and progress. [Standalone Android](android.en.md) streams only and keeps separate records.

## Streaming

On an anime page, click an aired episode that isn't downloaded (tap the episode card on phones). AniNest queries [your enabled sites and custom RSS feed](sources.en.md) in parallel. The list appears within 3 seconds with whatever has arrived, recommended release first; slower sources keep searching in the background and their releases are added as they come in. Each source gets up to 15 seconds. Refresh to retry failed sources.

With automatic probing enabled, trusted matches are tested continuously for 24 seconds. The order updates about once a second. Speeds average newly verified bytes over the elapsed test time. After five seconds without another piece, the previous data still counts toward the average. A concurrency limit splits testing into 24-second batches. Select a row anytime to play, or select the speed to see details.

- **Local first**: if the episode is already in your library it plays the local file without querying sites or starting a torrent, including when it arrives while you are choosing.
- **Batches**: the episode's file is found by name; when no single file matches, the files are listed for you to choose.
- **Buffering**: torrent info first, then the beginning and index of the file; playback starts once it can play. Short gaps wait and reconnect in place; long stalls offer retry or another source.
- **Change source / next episode**: the position is kept when switching source; by default, stable playback starts buffering one next episode from the same group. Next plays a local copy first, then reuses the preload, and opens the picker if no match is available.
- **Progress**: local playback, streaming and mpv share one progress per episode. Follows with only online progress appear under Continue watching. Watching without following never creates a follow.

## When switching modes

- To online: running downloads are paused (not deleted); nothing is queued, picked, upgraded or re-sourced automatically. Unfollowing only removes the subscription.
- Back to library: paused tasks resume and missed episodes are filled in as usual. If folders aren't confirmed or available (e.g. the media folder isn't mounted in Docker), automatic downloads stay paused and Settings says why.
- Long series (over 25 episodes) whose download range wasn't confirmed don't back-fill all old episodes automatically.

## Platform limits

Check whether the episode is already in the library. Existing files use the complete-file player even in Online mode. Streaming below means watching a partial download.

| Client | Library file | Streaming |
| --- | --- | --- |
| Windows local | In-app player with mpv fallback | In-app player or mpv |
| macOS local | MKV remuxed to HLS, mpv if needed | mpv for MKV |
| Chrome / Edge | Direct play or server audio conversion | Browser codecs |
| Safari / iPhone / iPad | MKV via HLS | Choose MP4 for MKV sources |
| Remote desktop | Server media in the system WebView | Switch sources if the WebView cannot decode it |
| Standalone Android | No library | Native Media3 playback |

## Missing sound or subtitles

- **Complete files**. Remuxing preserves the video codec. The Docker image bundles a minimal FFmpeg to convert unsupported audio such as DTS, TrueHD or MP3 to AAC when needed. Video such as HEVC still requires device support. On web and remote desktop, copy a signed library playback link into VLC, mpv or Infuse. Keep the link private.
- **Subtitles**. The player supports external ASS, SRT and VTT, MKV text tracks and embedded fonts. Browser streaming lacks a complete file for remuxing, subtitle extraction or audio conversion. Choose a release with a matching external subtitle filename.
- **Android**. Media3 handles playback with additional FFmpeg audio decoding. MKV, high bit depth, complex ASS styling and fonts depend on the device and release. There is no server transcoding fallback.
- **Switching sources**. For a black screen, try MP4 with H.264 video and AAC audio. When pieces stop arriving, [switch sources](#streaming) to keep your position.

## Progress and enhancements

Adjust resume and auto-play in Settings → Advanced → Playback. On supported players, skip buttons appear when AniSkip has timestamps.

Under Settings → Advanced → Video enhancement, desktop Local Mode offers FSR upscaling and 2× RIFE interpolation. Either option launches mpv. Interpolation components download on demand and use Vulkan on Windows or CoreML on Apple silicon with macOS 15+. For stuttering, disable enhancements first, then check decoding and network speed. See [Getting started](getting-started.en.md).

## Danmaku

You can send danmaku (scrolling comments) during playback and see them in sync with the video. Remote comments come from the [dandanplay open danmaku network](https://www.dandanplay.com/), matched by Bangumi entry and episode number, with specials not matched yet. Sign in under "Settings → AniNest account" to see remote comments and those from other users, and to post your own for everyone to see. Self-hosted servers can also fetch them directly by setting `ANINEST_DANDANPLAY_APP_ID` and `ANINEST_DANDANPLAY_APP_SECRET` to their own credentials. Use the Danmaku button in the toolbar (on phones, More → Danmaku settings) to toggle comments and adjust opacity, display area and size. By default comments use the top three quarters of the picture to stay clear of subtitles. Settings are saved on each device.

On desktop, type a comment in the player toolbar and press Enter to send it (up to 100 characters). On phones, tap Add a comment below the video in portrait, or the input in the bottom bar in landscape; tap A to choose scrolling, top or bottom placement and a color. If the cloud service is unreachable, comments you send are kept only in the local or server database and included in data exports.

Fetched comments are cached: one hour for new episodes and longer for older ones. Caches unused for 7 days are removed. When mpv takes over on desktop, comments appear as a secondary subtitle; press B to toggle them. System picture-in-picture and external players don't show danmaku.

## Cache

On desktop and server hosts, the stream cache is under `online-stream` in the app cache folder, capped at 20 GiB while keeping at least 2 GiB free on disk.

The picker keeps every sample and continues buffering up to two recommendations after testing. Other candidates switch to upload only. Online transfers share verified pieces by default and seed completed torrents while cached, subject to peer demand and upload limits. Choosing a source releases the others. Closing the picker or player releases its cache once the last user leaves. A heartbeat timeout handles disconnects and startup clears abandoned data. Streaming shares the speed limits in Settings and gets priority while active.

Android defaults to 4 GiB, controls metered playback and probing separately, and pauses and saves progress on leaving the foreground.
