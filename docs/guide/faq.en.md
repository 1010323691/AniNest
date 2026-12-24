# FAQ

[简体中文](faq.md) · **English** · [All guides](../README.en.md)

[Setup and access](#setup-and-access) · [Following and downloads](#following-and-downloads) · [Sources and playback](#sources-and-playback)

## Setup and access

### Why is Online mode or the APK missing?

Download the desktop app or Android APK from [Releases](https://github.com/1010323691/AniNest/releases/latest). For remote playback, update the desktop app and Docker server together. [Standalone Android](android.en.md) always runs in Online mode.

### macOS says the app can't be opened (developer cannot be verified)

The app is ad-hoc signed without a Developer ID certificate. In "Applications", right-click AniNest and choose "Open".

### Forgot the web edition's access password

See [NAS / Docker Deployment → Web Edition vs. Desktop Edition](deploy.en.md#web-edition-vs-desktop-edition).

### The web page still looks old after a server upgrade

Servers up to 1.2.1 did not tell browsers to re-check the home page, so a phone could show the new version number with the old interface, for example without "AniNest account" in Settings. Refresh the page once in the browser. An iPhone Home Screen icon has no refresh button: open the address in Safari and refresh, and if the icon still shows the old page, delete it and add it again. Later versions switch to the new interface by themselves.

### Discover, Schedule and show details won't load

Run the [network check](sources.en.md#network-check). Covers and show details depend on metadata access. Adding a release site only helps find episodes.

## Following and downloads

### No releases are ever found after following a show

1. Make sure there is at least one enabled source site under "Settings → Sources"; see [Source Sites](sources.en.md).
2. Check whether the source site itself is reachable (e.g. Mikan Project usually can't be reached directly from mainland China), and configure a proxy if needed.
3. Check whether the fansub group, include / exclude words in the subscription settings, or the global exclude words are too strict.
4. Right after a new episode airs, releases may not be out yet, or AniNest may still be in "Wait for better releases" (60 minutes by default).
5. Try the Japanese title or an alias as the search keyword; if the source site supports it, you can also enter a "Custom RSS".

Entries marked "Title unconfirmed" in the release list are never downloaded automatically; once you've checked one is correct, you can choose "Use this" manually.

### "Missing N episodes" is shown

These are episodes that aired more than two days ago and still have no release that meets your requirements. You can relax the resolution / subtitle fallback order, switch to another fansub group, or add other source sites; see [Following and Release Selection](subscription.en.md).

### Episode numbers don't match, or the previous season was downloaded

When a sequel is released with continuous episode numbering, AniNest converts the numbers automatically; when it can't work them out, the release is marked "Episode number pending" and you just pick it manually. You can also set an "Episode offset" in the subscription settings.

### Why are downloads paused after switching?

Online mode preserves download progress. Switch back to Library, confirm writable folders and check Docker’s `/data` mount. Confirm the download range for shows over 25 episodes.

### Downloads are slow or have no speed at all

- Forward the BT listening port (default 6881) on your router to this device; the Downloads page shows whether the port is reachable from the internet. The Docker edition cannot map the port automatically, so forward `BT_PORT` manually.
- When the Windows Firewall prompt appears, allow "Private networks".
- Tasks with no speed for a long time show "Waiting for peers" and give up their slot to the tasks behind them; [switching rules](subscription.en.md#upgrades-and-source-switching) determine whether an alternative joins a stalled task. Rare releases may take longer.

### Disk usage doubled after organizing into the library

Check whether copying was selected. If hard links are preferred, confirm both folders share a filesystem and, in Docker, a single mount. See [hard links and copying](library.en.md#hard-links-and-copying).

## Sources and playback

### Why are there no sources or why does playback stall?

Check that the episode has aired, a [site](sources.en.md) is enabled and any custom RSS feed matches the season. Loaded covers only confirm metadata access. If no pieces arrive, try a release with recent activity. On Android check metered permissions and cache space. See [Online mode](online.en.md).

### Clicking play says the player was not found

- **Windows**: the installer bundles mpv. If you're using a build without mpv, install mpv and set `ANINEST_MPV_BIN` as described in [Windows Desktop Edition → Player](windows.en.md#player-mpv), then **fully quit from the tray** and reopen.
- **macOS**: the app bundles mpv, which requires macOS 15 or later. On older versions, download mpv.app from the [mpv website](https://mpv.io/) and drag it into "Applications", or run `brew install --cask mpv`, then click "Check again".

### Black screen, artifacts or stuttering during playback

For streaming try an H.264/AAC MP4. On local desktop, disable enhancements first. If artifacts persist, turn off hardware decoding in Settings → Advanced → Playback. See [sound and subtitles](online.en.md#missing-sound-or-subtitles).

### The web edition can't play a video

For library files, open the signed link in an external player and keep it private. For streams, choose a [browser-compatible source](online.en.md#platform-limits).

### The skip intro/outro button doesn't appear

Intro and outro times come from the community database AniSkip. Less popular shows and newly aired episodes usually have no data yet; in that case no button is shown, and playback is unaffected.

## How do I report a problem

On Android, include the device model, OS version, steps to reproduce and screenshots with private details removed. On desktop or web, click "Export diagnostics" (redacted) in "Settings → Advanced → Data & diagnostics" and attach it to [GitHub Issues](https://github.com/1010323691/AniNest/issues).
