# Network and fallback data sources

[简体中文](network.md) · **English**

Show information and covers come from Bangumi (`api.bgm.tv`, `lain.bgm.tv`), which cannot be reached directly from mainland China. If you do nothing about it, Discover, Schedule and show details will not load. Pick either of two fixes, both under "Settings → Advanced → Network":

- **If you have a proxy**: enter it. This is more reliable and also applies to downloads;
- **If you don't**: choose a fallback data source.

The "Network check" step of the first-launch setup automatically tests connectivity to the official source and each fallback source. If the official one is unreachable, it recommends a working fallback that you can enable with one click.

## Proxy

`http`, `https` and `socks5` are supported, e.g. `http://127.0.0.1:7890`; if authentication is required, write `http://username:password@host:port`. Leave it empty to connect directly.

The password in the address is never written to the database: on Windows it is stored in Credential Manager, on macOS in Keychain (entries containing AniNest), and in the server edition in `config/proxy-password` inside the data directory (readable by the owner only).

## Fallback data sources

| Option | Description |
| --- | --- |
| None (default) | Official source only; for when you can reach Bangumi directly or have already entered a proxy |
| bgm.lat | Third-party reverse proxy (API `api.bgm.lat`, images `lain.bgm.lat`) |
| AniBT | Third-party reverse proxy (API `bgmapi.anibt.net`, images `bgmimg.anibt.net`) |
| Custom | Enter the API URL and image URL of your own reverse proxy; the image URL must be https and match the image domain in the content your proxy returns. Leave it empty to keep loading images from the official source |

How it works:

- **Always tries the official source first**: only when it is unreachable or times out does AniNest switch to the fallback, and for the next 30 minutes it goes straight to the fallback instead of waiting for the official source to time out every time. A temporary official error (429, 5xx) switches to the fallback for that one request only; an official 4xx means the request itself is wrong, so the source is not switched.
- **Covers switch too**: once a cover fails to load from the official source but succeeds from the fallback, all covers go to the fallback first for the rest of that run.
- **Public information only**: fallback sources are used only to read public show information and covers; no account information is sent. Third-party reverse proxies are run by others and may stop working at any time; if one does, switch to another option or use a proxy.

## Which addresses AniNest contacts

AniNest has no telemetry. It only contacts: Bangumi (or the fallback data source you enabled), the bangumi-data data files (via jsDelivr or GitHub), AniSkip (to look up intro/outro times during playback), GitHub Releases / GHCR (to check for updates), the source sites you added, the notification channels you configured, and the BT network itself.
