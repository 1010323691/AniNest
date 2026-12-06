# FAQ

[简体中文](faq.md) · **English**

## Discover, Schedule and show details won't load

AniNest needs access to Bangumi, which cannot be reached directly from mainland China. Enter a proxy under "Settings → Advanced → Network", or choose a "Fallback data source"; see [Network and Fallback Data Sources](network.en.md). If a third-party fallback stops working, switch to another one.

## No releases are ever found after following a show

1. Make sure there is at least one enabled source site under "Settings → Sources"; see [Source Sites](sources.en.md).
2. Check whether the source site itself is reachable (e.g. Mikan Project usually can't be reached directly from mainland China), and configure a proxy if needed.
3. Check whether the fansub group, include / exclude words in the subscription settings, or the global exclude words are too strict.
4. Right after a new episode airs, releases may not be out yet, or AniNest may still be in "Wait for better releases" (60 minutes by default).
5. Try the Japanese title or an alias as the search keyword; if the source site supports it, you can also enter a "Custom RSS".

Entries marked "Title unconfirmed" in the release list are never downloaded automatically; once you've checked one is correct, you can choose "Use this" manually.

## "Missing N episodes" is shown

These are episodes that aired more than two days ago and still have no release that meets your requirements. You can relax the resolution / subtitle fallback order, switch to another fansub group, or add other source sites; see [Following and Release Selection](subscription.en.md).

## Episode numbers don't match, or the previous season was downloaded

When a sequel is released with continuous episode numbering, AniNest converts the numbers automatically; when it can't work them out, the release is marked "Episode number pending" and you just pick it manually. You can also set an "Episode offset" in the subscription settings.

## Downloads are slow or have no speed at all

- Forward the BT listening port (default 6881) on your router to this device; the Downloads page shows whether the port is reachable from the internet. The Docker edition cannot map the port automatically, so forward `BT_PORT` manually.
- When the Windows Firewall prompt appears, allow "Private networks".
- Tasks with no speed for a long time show "Waiting for peers" and give up their slot to the tasks behind them; when a download stalls, other releases are automatically added and downloaded in parallel. Rare releases may take longer.

## Disk usage doubled after organizing into the library

The download folder and the library are not on the same partition / mount point, so hard links aren't available and copying is used instead. Put both on the same drive (for the Docker edition, under the same `MEDIA_DIR`).

## Clicking play says the player was not found

- **Windows**: the installer bundles mpv. If you're using a build without mpv, install mpv and set `ANINEST_MPV_BIN` as described in [Windows Desktop Edition → Player](windows.en.md#player-mpv), then **fully quit from the tray** and reopen.
- **macOS**: the app bundles mpv, which requires macOS 15 or later. On older versions, download mpv.app from the [mpv website](https://mpv.io/) and drag it into "Applications", or run `brew install --cask mpv`, then click "Check again".

## Black screen, artifacts or stuttering during playback

Turn off hardware decoding in "Settings → Advanced → Playback" and try again.

## The web edition can't play a video

Browsers don't support some codecs (commonly HEVC). Click "Copy link" and open it in VLC, mpv or Infuse; the link is valid for 7 days and needs no password.

## The skip intro/outro button doesn't appear

Intro and outro times come from the community database AniSkip. Less popular shows and newly aired episodes usually have no data yet; in that case no button is shown, and playback is unaffected.

## macOS says the app can't be opened (developer cannot be verified)

The installer is unsigned. In "Applications", right-click AniNest and choose "Open".

## Forgot the web edition's access password

See [NAS / Docker Deployment → Web Edition vs. Desktop Edition](deploy.en.md#web-edition-vs-desktop-edition).

## How do I report a problem

Click "Export diagnostics" (redacted) in "Settings → Advanced → Data & diagnostics" and attach it to [GitHub Issues](https://github.com/1010323691/AniNest/issues).
