# Standalone Android app

[简体中文](android.md) · **English** · [All guides](../README.en.md)

The phone retrieves metadata and BT pieces itself and keeps follows and progress locally. Sign in to [sync them with your other devices](data.en.md#account-sync). To watch your NAS library with its existing progress, open the [server](deploy.en.md) in a phone browser.

## Install and update

On ARM64 phones running Android 8.0 (API 26) or later, download `AniNest-<version>-android-arm64.apk` from [Releases](https://github.com/1010323691/AniNest/releases/latest) and open it to install. Keep Android System WebView updated. For source builds see the [Android build guide (Chinese)](../dev/android.md).

Check for updates in Settings looks for a release with the matching APK. In-place upgrades require the same package name and signing key. Keep your key for self-built apps. Uninstalling or clearing app data removes local follows, settings and progress.

## Watch an episode

1. Add a [source or RSS feed](sources.en.md) you have permission to use during setup and run the network check. You can also add it later in Settings → Sources. No server address or library folders are needed.
2. Search in Discover. Follow the show to save it to My Anime or open its details for one episode.
3. Tap an aired episode, compare subtitles, resolution and sources, and pick a release. For a batch, select the right file if prompted and wait for buffering.
4. Leaving the foreground pauses playback and saves progress. The player and streaming session are released when the app stops. Resume from the show page. Background downloads, Library mode and remote sign-in are unavailable.

## Data and storage

On unmetered networks, all eligible releases are tested together by default. To limit concurrency, choose 2, 5 or 10 under Settings → Playback → Concurrent tests. On the first upgrade, the old value of 2 changes to Unlimited. Limits set after upgrading are preserved.

In Settings → Playback, enable **Play on metered networks** to reveal the separate **Probe on metered networks** switch. Both are restricted by default. Without standing permission, confirm metered playback for each foreground session. Probing, prebuffering and playback can upload as well as download BT data. On a limited plan, use an unmetered network and disable automatic probing and next-episode prebuffering.

The **Online cache limit** defaults to 4 GiB. Choose 2, 4, 8, 16 or 32 GiB. If space runs low, leave playback and tap **Clear unused cache**. The cache is temporary.

For a black screen, missing audio or subtitle issues, try an H.264/AAC MP4. See [player compatibility](online.en.md#platform-limits) and [source selection](online.en.md).
