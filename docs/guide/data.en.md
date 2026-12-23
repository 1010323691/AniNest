# Data and backup

[简体中文](data.md) · **English** · [All guides](../README.en.md)

Local desktop stores settings, follows and progress on this computer. Browser and remote desktop sessions use server data. Switching hosts keeps records separate. Signing in [syncs shows and progress between devices](#account-sync). Check the active host before backing up and copy media and downloads separately. The `online-stream` cache can be rebuilt.

[Standalone Android](android.en.md) uses private app storage. Uninstalling or clearing app data removes local records. Clearing unused cache only frees cache space. The paths and export steps below apply to desktop and server hosts.

## Where the data directory is

| Platform | Data directory |
| --- | --- |
| Windows | `%LOCALAPPDATA%\AniNest\` (i.e. `C:\Users\<username>\AppData\Local\AniNest\`) |
| macOS | `~/Library/Application Support/AniNest/` |
| NAS / Docker | `/config` inside the container, mapped to `CONFIG_DIR` in `.env` on the host (default `deploy/config/`) |

Set the `ANINEST_DATA_DIR` environment variable to use another directory (portable mode). In the desktop edition, "Settings → Advanced → Data & diagnostics" opens the data folder and the log folder directly.

| Subdirectory / file | Contents |
| --- | --- |
| `database/aninest.db` | SQLite database (plus the `-wal` and `-shm` files): all settings, followed shows, episodes, download tasks, watch progress, network cache |
| `backups/` | Automatic snapshots taken before database migrations; the latest 5 are kept |
| `cache/` | Cache of show information, covers and web-edition subtitles; safe to delete, it is fetched again automatically |
| `logs/` | Runtime logs, split by day, kept for the last 7 days, capped at 200 MB in total |
| `runtime/` | Torrent and resume state of the download engine (`torrents/`), player runtime files (`mpv/`) |
| `config/` | Server edition only: proxy password, notification channel credentials, etc. (readable by the owner only); the desktop edition keeps these in the system credential store |

**Passwords and credentials** are never written to the database: on Windows they are stored in Credential Manager, on macOS in Keychain (entries containing AniNest), and in the server edition in `config/` from the table above.

## Account sync

Sign in under "Settings → AniNest account" and your shows and watch progress follow your account. You can sign in on the desktop app, standalone Android and the NAS / Docker server. In the browser and in remote desktop mode you sign the server in; see [Accounts on a server](#accounts-on-a-server).

- **What syncs**: follows, paused and archived state, per-show settings such as fansub group and resolution, and the position and watched mark of every episode. Video files, release sites, folders and other settings stay on the device. Custom RSS addresses may contain keys, so they are never uploaded; a new device asks you to enter them again.
- **First sign-in**: shows on this device and in the account are combined and nothing is removed. Each episode takes the most recent position, and watched episodes stay watched.
- **Afterwards**: changes upload within seconds. Changes from other devices arrive when you open the app or return to it. Everything works offline and catches up later.
- **Downloads on a new device**: online mode (including Android) syncs shows and progress only. Library mode doesn't start downloading by itself. It lists the shows with the estimated space needed and the space available, then lets you import files you already have, or download unwatched episodes or everything. Shows whose aired episodes are all imported need no further confirmation. If another device widens a show's download range, it is listed for confirmation too. Estimates come from the releases found or from files of the same resolution on this device, so the real size will differ. After choosing "Later", reopen the list from the top right of "My Anime" or "Downloads".
- **Unfollowing** syncs to your other devices, which keep their files and watch history. Deleting all of a show's files in Manage files unfollows it, and that syncs too.
- **Switching accounts**: if this device was syncing with another account, it asks before merging and doesn't sync until you agree.
- **Turning it off**: use the switch on the account page. Your shows and progress stay on the device after you turn sync off or sign out.

### Accounts on a server

- **One account per server**: sign in once from the browser or remote desktop mode. Everyone who opens this server shares its shows and progress and posts danmaku as that account. To keep people separate, run one server for each.
- **Before signing in**: set the web access password. Use HTTPS over the internet, because your account password passes through this server on its way to the AniNest cloud service. The server does not keep it.
- **Sign-in state** is stored in `config/cloud-session` on the server (readable by its owner only). It is not in the database or in exported backups. Copying the whole `config/` directory takes it along, so don't share that directory.
- **Downloads**: synced shows you confirm are downloaded to the server, not to the phone or computer you are using.

## Backup and migration

**Export / import** (recommended): "Settings → Advanced → Data & diagnostics → Backup & migration" exports your settings, follow list (including any pinned fansub group) and watch progress, which you can import on another device; the desktop and NAS editions are interchangeable. Shows you already follow are skipped on import. Saved watch progress is restored when the matching videos are added to the library.

**Copying the whole directory**: quit AniNest completely, then copy the entire data directory; on a new computer, put it back in the same location (or point `ANINEST_DATA_DIR` to it). If the media folder path differs on the new computer, change the library location in Settings, then open the library once to sync it automatically. Proxy passwords and notification channel credentials in the system credential store do not move with it and must be entered again.

## Diagnostics and logs

- When reporting a problem, click "Export diagnostics" in "Settings → Advanced → Data & diagnostics": it contains the version, runtime status, redacted settings and recent logs. Attach it when filing an issue.
- For more detailed logs, raise the log level in "Settings → Advanced → Data & diagnostics"; DEBUG / TRACE automatically revert to INFO after 24 hours.

## Restoring defaults and removing everything

- "Restore defaults" at the bottom of "Settings → Advanced" resets settings only; followed shows, downloads and media files are not affected.
- Uninstalling the app does not delete the data directory. To remove everything, delete it manually; for Windows see [Uninstall](windows.en.md#uninstall).
- If you forgot the web edition's access password, see [NAS / Docker Deployment](deploy.en.md#web-edition-vs-desktop-edition).
