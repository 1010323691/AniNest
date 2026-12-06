# Windows desktop edition

[简体中文](windows.md) · **English**

This page covers installing the Windows desktop edition, the player, the tray, upgrading and uninstalling. To build the installer from source yourself, see [Windows Build](../dev/build-windows.md) (in Chinese).

There are two ways to run AniNest on Windows:

| Form | For | Description |
|---|---|---|
| **Desktop edition** (this page) | Your own computer | App window + tray, playback inside the app (an mpv window with upscaling / interpolation on) |
| Server edition | An always-on Windows machine you want to reach from a phone or TV browser | Use Docker Desktop or run `aninest-server` directly; see [NAS / Docker Deployment](deploy.en.md) |

## System requirements

- Windows 10 1809 or later, or Windows 11, x64.
- WebView2 runtime: included with Windows 11; if it is missing on Windows 10, the installer downloads and installs it.
- Nothing else to install: the C/C++ runtime is statically linked, and the installer bundles the mpv player and the Vulkan loader, so there is no extra software or .NET to download.
- Disk: about 310 MB after installation (mpv is about 125 MB, and the ffmpeg used to extract subtitles for the built-in player about 170 MB); show files take whatever space they need.

## Installation

1. Download `AniNest_<version>_x64-setup.exe` from [Releases](https://github.com/1010323691/AniNest/releases) and double-click it.
2. The installer is **unsigned**, so SmartScreen shows "Windows protected your PC": click "More info" → "Run anyway". You can first verify it against the `.sha256` file on the same page:

   ```powershell
   Get-FileHash .\AniNest_<version>_x64-setup.exe -Algorithm SHA256
   ```

3. The installer installs for the current user only and **does not need administrator rights**. The app is installed to `%LOCALAPPDATA%\AniNest\`, and "AniNest" appears in the Start menu.
4. The download engine listens on a BT port (default 6881, changeable under "Settings → Advanced → Downloads"). When the Windows Firewall prompt appears, check "Private networks" and allow access; if you deny it, downloads still work, just with fewer connectable peers.

> The program directory and the data directory are the same folder, `%LOCALAPPDATA%\AniNest\`: program files (`AniNest.exe`, `mpv\`, `uninstall.exe`, etc.) sit in the root, and data lives in subdirectories such as `database\` and `logs\`, so they never overwrite each other.

The first launch runs the three-step setup ("Choose where to store anime" → "Add a source site" → "Network check"); see [Getting Started](getting-started.en.md#first-launch-setup).

## Player (mpv)

The desktop edition plays inside the app by default; MKV embedded subtitles are extracted with the ffmpeg bundled in the installer. It switches to a separate mpv window when upscaling or interpolation is on, and automatically when the built-in player can't decode a file (common on PCs without the HEVC extension), saving your position first.

In the mpv window: hardware decoding, resume playback, auto-play next episode, automatic intro/outro skipping (when community data exists), and automatic loading of subtitles with the same name; each show remembers the subtitle and audio track you last chose. Use mpv's own control bar and shortcuts to switch subtitles / audio tracks, change speed and go full screen; press `s` to take a screenshot (saved to "Pictures\AniNest"), and `>` / `<` to go to the next / previous episode.

The app looks for mpv in the following order and uses the first one it finds:

1. The file specified by the `ANINEST_MPV_BIN` environment variable;
2. `mpv\mpv.exe` in the installation directory (bundled with the installer);
3. `mpv.exe` on `PATH`.

If none is found, clicking play reports that the player was not found. You can install one yourself, tell the app where it is with an environment variable, then fully quit AniNest from the tray and reopen it:

```powershell
winget install --id shinchiro.mpv
```

```powershell
[Environment]::SetEnvironmentVariable('ANINEST_MPV_BIN', 'C:\Program Files\MPV Player\mpv.exe', 'User')
```

The app gives mpv its own configuration directory (`%LOCALAPPDATA%\AniNest\runtime\mpv`) and never reads or changes your own mpv configuration. Hardware decoding is on by default; if some graphics cards show artifacts or a black screen, turn it off in "Settings → Advanced → Playback", where you can also turn off resume playback, auto-play next episode and automatic intro/outro skipping.

## Tray, launch at login and multiple instances

- Clicking the window's close button minimizes to the tray by default, and checking and downloading continue in the background; to really quit, right-click the tray icon and choose "Quit". You can turn off "Keep running in tray when closed" in "Settings → General".
- With "Launch at login" on, AniNest starts straight into the tray at login without opening the main window.
- Only one AniNest can run at a time; opening it again brings the running window to the front.

## Data and logs

All data is in `%LOCALAPPDATA%\AniNest\`; for what each subdirectory means and how to back up and migrate, see [Data and Backup](data.en.md). Proxy passwords and notification channel credentials are stored in Windows Credential Manager (entries containing AniNest under "Control Panel → Credential Manager → Windows Credentials").

## Upgrading

The app checks for a new version at launch and every 6 hours after that. When one is found, a dialog shows what's new; click "Update now" and it downloads, verifies the signature, installs and restarts automatically, keeping your settings, followed shows and progress. You can also click "Check for updates" at the bottom of the left sidebar, or simply run the new version's installer over the old one (quit fully from the tray first).

## Uninstall

Uninstall AniNest from "Settings → Apps → Installed apps", or run `%LOCALAPPDATA%\AniNest\uninstall.exe`.

- Uninstalling removes only the program files (including `mpv\`), the Start menu shortcut and the uninstall entry; **the data directory and media files are kept**, so everything is as before after reinstalling. The uninstaller's "Delete the application data" option clears the interface cache directory `%LOCALAPPDATA%\com.aninest.desktop\` (WebView data), not your show data.
- To remove everything: after uninstalling, manually delete `%LOCALAPPDATA%\AniNest\` and `%LOCALAPPDATA%\com.aninest.desktop\`; show files are in the library location you set, delete them as needed.
- Startup entry and passwords in Credential Manager: before uninstalling, turn off launch at login and clear the proxy and notification channels in Settings, or remove them manually afterwards in "Task Manager → Startup apps" and Credential Manager.

For common questions, see the [FAQ](faq.en.md).
