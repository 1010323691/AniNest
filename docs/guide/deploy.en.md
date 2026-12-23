# NAS / Docker deployment

[简体中文](deploy.md) · **English** · [All guides](../README.en.md)

Run the server on a NAS or always-on computer to share follows, files and progress. Sign in from a phone browser or [connect a desktop client](#connecting-from-windows--macos-desktop-remote-client-mode). [Standalone Android](android.en.md) keeps separate records.

## Docker deployment (recommended)

The image is published on GHCR: `ghcr.io/1010323691/aninest` (linux/amd64), so there is nothing to compile.

1. Create a new directory, put `docker-compose.yml` and `.env.example` from the repository's [`deploy/`](../../deploy/) folder in it, copy the latter to `.env` and edit as needed:

   | Variable | Default | Description |
   |---|---|---|
   | `WEB_PORT` | 8686 | Web port |
   | `BT_PORT` | 6881 | BT listening port (tcp + udp), the same inside and outside the container; forwarding it on your router speeds up downloads, and the Downloads page shows whether the port is reachable from the internet |
   | `PUID` / `PGID` | 1000 / 100 | User to run as; generated files are owned by this user. **Must match the owner of `MEDIA_DIR`**, otherwise organizing or deleting library files on unfollow will fail with permission denied |
   | `CONFIG_DIR` | `./config` | Database, settings, logs |
   | `MEDIA_DIR` | `./media` | Media root; `Downloads` (in progress) and `Anime` (organized shows) are created under it automatically |
   | `IMAGE` | `ghcr.io/1010323691/aninest:latest` | Image; use a versioned tag (e.g. `:0.2.0`) to pin that version |
   | `UPDATER_TOKEN` | `aninest-updater` | Token AniNest uses to call the updater. **Change it to a random string** (e.g. the output of `openssl rand -hex 16`); the startup log warns you while it is still the default |

2. Start:

   ```bash
   docker compose up -d
   ```

3. Open `http://<host-address>:8686`, set a password and follow [first-launch setup](getting-started.en.md#first-launch-setup) for folders, sources and networking.

The default image tracks stable releases. Select [Online mode](online.en.md) during setup to skip folder configuration. Switching from web or remote desktop changes the entire server and pauses library downloads. Confirm `MEDIA_DIR` is writable before switching back.

> [!WARNING]
> For access from outside your home network, prefer a VPN or a reverse proxy; do not expose the port directly to the internet.

### Updating

Same as the desktop edition: AniNest checks for a new version when the web page opens and every 6 hours after that (you can also click "Check for updates" at the bottom of the left sidebar). When a new version is found, a dialog shows what's new; nothing is updated until you click "Update now".

- One-click updates rely on the updater container `aninest-updater` in the compose file ([community-maintained Watchtower](https://github.com/nicholas-fedor/watchtower), HTTP API mode): it never updates on its own schedule; only when AniNest asks does it pull the new image, recreate the AniNest container with the original configuration and delete the old image. It only manages containers with the `aninest` scope label, so other containers on the NAS are unaffected, and it exposes no ports.
- Configuration and media live in the mounted directories, so recreating the container does not affect data; download tasks resume automatically after the restart. Once the service is back, the page reloads by itself and shows the "What's new" dialog.
- If you don't want the updater: delete the `updater` section and the two `ANINEST_UPDATER_*` lines from the compose file, and the dialog will instead tell you to run `docker compose pull && docker compose up -d` manually. Synology Container Manager, QNAP Container Station, Unraid and similar tools can also use their own "update image" function.
- The check looks at the image version that the `IMAGE` tag points to on GHCR: the default `latest` follows stable releases.
- Rollback: change `IMAGE` in `.env` to an older version (e.g. `ghcr.io/1010323691/aninest:0.2.0`), then run `docker compose up -d`; while a version is pinned you will not be prompted to update.

### Building from source

If you want to change the code or run on a non-amd64 machine (e.g. an ARM NAS), build it yourself (the first build compiles the download engine and takes about 10–20 minutes):

```bash
scripts/fetch-deps.sh          # optional; if skipped, the build downloads them automatically
cd deploy
[ -f .env ] || cp .env.example .env
docker compose -f docker-compose.yml -f docker-compose.build.yml up -d --build
```

Self-built images do not check for updates and are not managed by the updater; to upgrade, pull the new source and run the commands above again.

### Laying out the library directories

- The download folder and the library must be under the **same mount point** (both are in `MEDIA_DIR` by default). Organizing uses hard links, so files don't take up double the space and seeding is unaffected; separate mounts fall back to copying.
- To have shows appear in the NAS's video share and be scraped by Jellyfin / Emby / Plex as well, point `MEDIA_DIR` to a subdirectory of that share. For the naming rules of the library folder `Anime`, see [Library Organization](library.en.md); all common media servers recognize them.
- Existing show folders can be registered under "My Anime → Import local anime" (registered in place, files are not moved); the container sees mounted paths, so any directory you want to import must be mounted into the container.

### Web edition vs. desktop edition

- "Open folder", "Launch at login" and "Keep running in tray when closed" appear only in the desktop edition.
- When choosing a directory, you browse directories on the server (inside the container).
- Sign in under "Settings → AniNest account" to sync shows and progress and see cloud danmaku. The whole server shares one account; see [Accounts on a server](data.en.md#accounts-on-a-server).
- Check [player compatibility](online.en.md#platform-limits) for your browser. Extracted MKV subtitles are cached in `/config/cache/subtitles`. Set `ANINEST_SUB_FONT=<family>=<file-path>` to supply a fallback font.
- After signing in on the web, a session cookie (30 days) is used; you can sign out or change the password on the Settings page. "Copy link" produces a signed link that external players can use without a password; it is valid for 7 days and all such links stop working when the password changes.
- The access password is set only on the web: on the first visit (stored as a hash), and changed later on the Settings page; 5 failed sign-ins lock that IP out for 15 minutes. `PASSWORD` (`ANINEST_PASSWORD`) in older `.env` files is no longer used: if you keep the old compose file and only update the image, the first start imports it as the web password when none has been set yet (remove it from `.env` and the compose file afterwards). The new compose file no longer passes this variable, so sign in once with the old password (completing the import) before switching to it; otherwise you will have to set a new password right away on your first visit.
- Forgot the password: stop the container, run `sqlite3 config/database/aninest.db "DELETE FROM app_settings WHERE key = 'web.password'"`, then start it again and set a new one.
- If a reverse proxy already handles authentication, set `ANINEST_AUTH=off` to disable the built-in access control.
- Behind a reverse proxy, set `TRUST_PROXY` in `.env` (passed as `ANINEST_TRUST_PROXY`) so the sign-in lockout counts the real client IP: list the source addresses or CIDR ranges the proxy connects from, comma-separated. If the proxy runs in a container on the same compose network, find its IP or the network subnet with `docker network inspect <network>`; a proxy on the host usually connects from that network's gateway (e.g. `172.17.0.1`, `172.18.0.1`). With a chain such as a tunnel or CDN in front of a reverse proxy, list every layer. Only requests from those addresses have `X-Forwarded-For` read, and the proxy must append or overwrite it (Nginx: `proxy_set_header X-Forwarded-For $proxy_add_x_forwarded_for;`); proxies that set only `X-Real-IP` are not supported and count as the proxy IP. The `1`/`true`/`*` (trust every source) form from 1.0.2 is gone: after upgrading, list the proxy addresses instead, or the log reports an error and the lockout counts the proxy IP. Prefer the proxy container's own IP over a gateway address, since Docker can also relay outside connections from the gateway. Make 8686 reachable only by the proxy: for a proxy on the host, publish it as `127.0.0.1:8686:8686`; for a proxy in another container, join it to AniNest's network and remove the port mapping. Otherwise devices on the same network can bypass the proxy and write the headers themselves. Unset, the direct connection IP is used.
- Online source selection shows the first results after up to 3 seconds by default and keeps searching slower sources in the background; to wait longer before the first list, raise it with `ONLINE_SOURCE_TIMEOUT_SECS` in `.env` (passed as `ANINEST_ONLINE_SOURCE_TIMEOUT_SECS`, 1 to 60); each source is then also allowed that long (at least 15 seconds).
- Directory selection can only browse within `/data` (`ANINEST_MEDIA_DIR`); use `ANINEST_BROWSE_ROOT` to set another root.
- Settings › Advanced › Data & diagnostics: export / import (settings, follow list and watch progress, portable between the desktop and NAS editions) and "Export diagnostics" (redacted). The database is snapshotted to `config/backups/` before each migration (5 kept).
- Health check: `GET /api/health` (database and download engine); the image's HEALTHCHECK uses it.
- Deleted media files and old files replaced by upgrades are moved to `.aninest-trash/<time>/` under the library and purged automatically after 30 days; until then you can restore them manually.
- When accessed through a reverse proxy, the original `Host` request header must be preserved (Nginx: `proxy_set_header Host $http_host;`): the server rejects write requests whose `Origin` and `Host` don't match, to stop other web pages from operating AniNest through your browser.

## Running directly without Docker

The server edition can be compiled and run directly on macOS / Linux / Windows (requires Rust and Node.js):

```bash
scripts/fetch-deps.sh
npm ci && npm run build
cd src-tauri && cargo build --release --no-default-features --features server --bin aninest-server
ANINEST_WEB_DIR=../dist ./target/release/aninest-server
```

Environment variables: `ANINEST_BIND` (default `0.0.0.0:8686`), `ANINEST_AUTH` (`off` disables access control), `ANINEST_BROWSE_ROOT` (root for directory selection on the web, defaults to the media root or the user's home directory), `ANINEST_DATA_DIR` (data directory), `ANINEST_MEDIA_DIR` (media root), `ANINEST_WEB_DIR` (web files directory), `ANINEST_TRUST_PROXY` (trusted reverse proxies, see above), `ANINEST_ONLINE_SOURCE_TIMEOUT_SECS` (seconds online source selection waits before showing the first results, default 3).

## Connecting from Windows / macOS desktop (Remote Client Mode)

In addition to browser access, the Windows and macOS desktop apps can connect directly to your Docker server in **Remote Client Mode**:

1. **Fresh install**: choose **Remote Client Mode** on first launch, enter your server URL (`http://` or `https://`, IP, domain and custom port supported, e.g. `http://192.168.1.10:8686`), click **Test** to verify reachability and API compatibility, then save and sign in.
2. **Existing desktop users**: open **Settings → Connection**, add and test your server profile, then click **Switch to Remote**. AniNest checks for active local downloads, gracefully stops the local engine and restarts in Remote Mode.
3. **Data and storage isolation**:
   - In Remote Mode the desktop app never starts a local download engine, scheduler or local business database; closing the app or shutting down your computer does not affect tasks on the Docker server.
   - Session tokens are stored securely in the OS keychain (macOS Keychain / Windows Credential Manager) and removed automatically when a profile is deleted.
   - Connection errors or expired sessions never fall back to Local Mode automatically.
   - Local Mode blocks network/NAS mounts (SMB/NFS/UNC) and symlinks pointing to them; use Remote Client Mode instead.
   - Desktop client updates and remote Docker server updates are managed independently: check server updates right from **Settings → Connection**.

Client logs and caches live in `remote/` under the local data directory. Check desktop updates in the sidebar.
