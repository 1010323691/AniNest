# Sources and network settings

[简体中文](sources.md) · **English** · [All guides](../README.en.md)

AniNest has no built-in sources and hosts or distributes no content. You can browse and follow first. For streaming or automatic downloads, enable a site you are authorized to use or add a custom RSS feed in the show’s subscription settings.

| Symptom | Start here |
| --- | --- |
| Show details load but no releases appear | [Add a source](#adding) and check the show's RSS feed |
| Covers and the calendar fail to load | [Test Bangumi access](#network-check) and choose a proxy or fallback |
| A release is listed but playback stalls | [Check transfer speeds](online.en.md#streaming) and [data settings](#probing-and-data-usage) |

## Adding

In "Settings → Sources" (or during the first-launch setup), paste a link and click "Detect & add". The format is detected automatically and a test search is run:

- **A link to the site's home page or any page on the site**: the site's RSS search format is worked out automatically;
- **An RSS link obtained from a search on the site**: recognized directly from the link format, keeping the filter parameters in your link.

Source sites are stored in the active host’s data directory and are not distributed with the code. Once detected they fall into two types: "Keyword search" searches by show title; "Series page" first finds the show's page on the site, then subscribes to that show's RSS.

On the Settings page the source list is collapsed into a one-line summary (how many are enabled out of the total); click it to manage them. Adding is at the top, and a filter box appears when there are more than 8 sites. Each site has a switch: a disabled site stays in the list but isn't searched, and you can turn it back on at any time.

## Automatically recognized source sites

**Names only; find the addresses yourself.**

| Name | Subscription method |
| --- | --- |
| Mikan Project (蜜柑计划) | Series page: first finds the show's page on the site and verifies the Bangumi subject, then subscribes to that show's RSS, giving the most accurate results; sequels without a series page are searched by franchise name (usually not directly accessible from mainland China) |
| DMHY (动漫花园) | Keyword search; plus a second search with search terms compiled by bangumi-data |
| Bangumi Moe (萌番组) | Keyword search |
| Kisssub (爱恋动漫) | Keyword search |
| MoeDM (末日动漫) | Keyword search; plus a second search with search terms compiled by bangumi-data |
| ACG.RIP | Keyword search |
| AniBT | Keyword search; entries carry Bangumi IDs, so the show can be confirmed exactly |
| Nyaa | Keyword search, plus a second search with the original Japanese title |

Other sites can also be recognized as long as they provide either of the RSS formats above; if one can't be recognized, you can enter a "Custom RSS" in a show's subscription settings.

## Searching and verification

- With "All sources" selected, all sites are searched at once and the results merged without duplicates (expand "Settings → Sources" and use "Source" below the list to use only one site).
- Releases found by keyword are checked against the show title before deciding whether to download automatically: Traditional and Simplified spellings are treated as the same, and the show's aliases (Simplified, Traditional and English titles from Bangumi and bangumi-data) count too; when the Traditional Chinese title uses different characters from the Simplified Chinese title, an extra search is run.
- Sequel searches may also use the series title. Check the season, episode or movie name. Releases awaiting title confirmation are excluded from automatic downloads.
- The fansub group, episode, resolution, Simplified/Traditional, softsub (embedded track) / hardsub, batch range and so on in torrent names are recognized by the built-in parser.

If no releases are found, see the [FAQ](faq.en.md#no-releases-are-ever-found-after-following-a-show) for troubleshooting.

## Network check

Show details and covers come from Bangumi (`api.bgm.tv` and `lain.bgm.tv`). Setup tests official and fallback endpoints. If the test fails, open Settings → Advanced → Network (Settings → Network on mobile) and select a working fallback or configure a proxy. A fallback provides public metadata and covers only. You still need a release source.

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

- **Show information**: Bangumi (or the fallback data source you enabled) and the bangumi-data data files (via jsDelivr or GitHub). The mobile Discover page asks `graphql.anilist.co` for carousel banners by MAL ID.
- **Playback**: AniSkip, to look up intro and outro times. When a self-hosted server has dandanplay credentials configured, playing a followed episode queries `api.dandanplay.net` for danmaku, sending only the Bangumi entry ID and dandanplay episode ID.
- **Update checks**: GitHub Releases / GHCR.
- **What you configured**: source sites and notification channels.
- **The BT network**.
- **The AniNest cloud service**: see below. There is no other telemetry.

### AniNest cloud service

Official builds connect to the cloud service; builds you make yourself don't by default. On desktop and servers, set the environment variable `ANINEST_CLOUD_URL` to an empty value at run time to turn it off entirely; the standalone Android app has no such switch.

- **Without signing in**: the app checks in every 2 minutes while in the foreground, sending only an anonymous device ID, platform and version, to count online and active users. The service records which dates the device was active. It doesn't query danmaku.
- **After signing in**: check-ins are linked to your account, and playback asks the cloud service for the episode's danmaku. The service stores:
  - Your email, nickname and the danmaku you post. Other viewers can see the danmaku; the nickname is sent along with it to the apps of other signed-in users but is not shown in the interface.
  - Which dates you were active, to count active users.
  - How many times a day you load danmaku: a number only, not which shows.
  - Your shows, their settings and per-episode progress. Only you can retrieve them, and you can turn [sync](data.en.md#account-sync) off on the account page. Custom RSS addresses and source sites are never uploaded.

## Probing and data usage

Fallback services handle metadata and covers only. Speed tests receive real BT pieces and prebuffering can prepare multiple releases. Uploads and downloads can begin before playback. For web and remote clients the server handles BT and the device receives a media stream. [Standalone Android](android.en.md) uses the phone network directly and restricts playback and probing on metered connections by default.
