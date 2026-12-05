# Source sites

[简体中文](sources.md) · **English**

AniNest **has no built-in source site addresses**, and does not host or distribute any content. Without a source site you can only browse shows; following a show finds and downloads nothing.

## Adding

In "Settings → Sources" (or step two of the first-launch setup), paste a link and click "Detect & add". The format is detected automatically and a test search is run:

- **A link to the site's home page or any page on the site**: the site's RSS search format is worked out automatically;
- **An RSS link obtained from a search on the site**: recognized directly from the link format, keeping the filter parameters in your link.

Source sites are stored in the local data directory and are not distributed with the code. Once detected they fall into two types: "Keyword search" searches by show title; "Series page" first finds the show's page on the site, then subscribes to that show's RSS.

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
- Sequels only match aliases that include the season number, so earlier seasons' releases aren't taken as this season's; movies and same-name shows aren't downloaded by mistake either. Uncertain releases are marked "Title unconfirmed" and only listed, not downloaded automatically.
- The fansub group, episode, resolution, Simplified/Traditional, softsub (embedded track) / hardsub, batch range and so on in torrent names are recognized by the built-in parser.

If no releases are found, see the [FAQ](faq.en.md#no-releases-are-ever-found-after-following-a-show) for troubleshooting.
