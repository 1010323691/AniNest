# Following and release selection

[简体中文](subscription.md) · **English**

This page explains how AniNest finds and chooses releases after you follow a show, and which rules you can adjust per show. Global preferences are in "Settings → Preferences", advanced options such as source switching, upgrades, fallbacks and global exclude words are in "Settings → Advanced → Selection & switching", and per-show rules are in "Subscription settings" on the show's details page.

## Checking for new episodes

- Checks run on the "Feed refresh interval" (default 30 minutes, adjustable from 10 to 1440 minutes); more often in the hours after an episode airs, less often for shows that haven't started or have finished.
- "Check all" in My Anime and "Check now" in the details page's follow menu run a manual check at any time.
- The release source defaults to "All sources": all sites are searched at once and duplicate releases are removed; you can also use just one of them (expand "Settings → Sources" and choose under "Source" below the list), and sites you don't want for now can be switched off. See [Source sites](sources.en.md) for how to add sites.

## Selection modes

Switch in "Settings → Preferences → Release selection":

| Mode | Behavior |
| --- | --- |
| Automatic (default) | Picks one release per episode by the "Selection rules" below, and may switch across fansub groups |
| Pick a group | After you click "Follow", releases are searched first and listed by fansub group (resolution, Simplified/Traditional, softsub (embedded track) / hardsub, episodes available); the show is followed only after you confirm. From then on only that release is downloaded, with no switching to other groups |

For a show with a picked group, you can "Change group" in its subscription settings at any time: episodes already downloaded are kept and the rest use the new group. You can also switch back to automatic selection.

## Selection rules

With automatic selection:

1. Releases are first filtered by preferred subtitles (default Simplified Chinese) and resolution (default 1080P). The library also compares measured download speeds.
2. For tied scores, the same fansub group as previous episodes is preferred, followed by revisions (v2) and smaller files; only one release is downloaded per episode.
3. After a new episode appears, candidates are collected for a while first ("Wait for better releases", default 60 minutes; 0 means choose immediately).
4. When an episode has no preferred release, other releases are used according to the "Resolution fallback order" and "Subtitle fallback order" (e.g. without 1080P, use 720P then 4K; without Simplified Chinese, use Traditional Chinese or raw (no subtitles) releases with no subtitle tag); if not set, only the preferred release is downloaded. If the preferred release appears later, it switches back automatically (requires auto-upgrade to be on).

### Measured download speeds

In library mode, **Advanced → Selection & switching → Use measured download speeds** is on by default. Your group, pinned version, keywords, allowed fallbacks and waiting period still apply.

- A single eligible episode release starts directly. Multiple versions of an episode are tested in parallel, for up to 24 seconds per batch. A season pack is tested even when it is the only pack, as it may take precedence over individual episodes.
- The comparison uses newly verified bytes over the whole sample. Sustained transfers outrank stalled ones. Quality and speed both contribute to the score. A test with no data is inconclusive. If none respond, the episode waits for a later refresh.
- When a download stalls, AniNest retests eligible alternatives and adds the fastest active one only if it beats the current download. Recent inactivity rules out a replacement. Auto-upgrades also require transfer evidence.
- Open the full release list to see test status and measured speeds. Manual selection can interrupt testing.
- When a candidate wins, the download keeps the existing connections and verified pieces. Only losing candidates are cleaned up. Testing those alternatives uses extra traffic. Queue limits, pauses or network interruptions can disconnect peers. Saved pieces remain available when the download resumes.

## Upgrades and source switching

| Feature | Behavior | Setting |
| --- | --- | --- |
| Auto-upgrade | When a clearly better release from another fansub group appears for an episode you haven't watched within a week, it is replaced automatically (revised releases from the same group don't trigger it), and the old file goes to the trash | Advanced → Selection & switching → Auto-upgrade releases (on by default) |
| Stall switching | If a downloading task gains less than the set progress within one period (default 10 minutes, 20 percentage points), another release of the same episode matching your preferences is added and downloaded in parallel; whichever finishes first is kept. Each episode switches only once, and nothing switches if no release matches your preferences | Advanced → Selection & switching → Stall check period, Minimum progress per period |
| Bad torrents | Releases whose torrent metadata can't be fetched or that fail to download are cleaned up automatically and replaced with another release | Automatic |
| Waiting for peers | Tasks with almost no download in 5 minutes temporarily give up their download slot so later tasks can start; they rejoin the queue once they have speed. Independent of source switching | Automatic |

On the Downloads page, two sources downloading in parallel are merged into one entry; you can choose manually with "Keep only this source" or "Switch back".

## Per-show subscription settings

| Item | Description |
| --- | --- |
| Release group | Automatic or a specific fansub group |
| Must include / Exclude | Separate multiple words with commas or spaces; write `/…/` for a regex. Include words can be set to "Match any include word"; exclude words are merged with "Settings → Advanced → Selection & switching → Global exclude words" |
| Search keyword | If no releases are found, change it to the Japanese title or an alias |
| Custom RSS | Once set, releases are fetched only from this URL |
| Episode offset | Used when a sequel is released with overall episode numbers; leave empty to work it out automatically |
| Start from episode | Earlier episodes are not downloaded automatically |
| Skipped episodes | These episodes are not downloaded automatically, e.g. `3, 7-9` |

## Manual intervention

- Entries in the release list whose show title is uncertain are marked "Title unconfirmed" and not downloaded automatically; you can choose one manually with "Use this".
- When the episode number can't be worked out, it is marked "Episode number pending"; click "Confirm episode" to choose and lock it.
- "Reset import" for a single episode on the Downloads page: stops that episode's tasks, clears its source-switching and fallback history, and matches releases again.

## Followed shows in My Anime

The following list is now part of "My Anime"; see [Library organization](library.en.md#my-anime).

- Followed-show cards show the downloaded and unwatched episode counts. When the total is known, download progress appears as “Got 9/11”. **Missing** means episodes that aired more than two days ago and still have no matching release; check the fansub group, resolution and keywords, or try another source site. If notifications are on, you'll be alerted.
- The follow button on the details page shows the current status (Following / Paused / Archived); open it for Check now, Pause, Archive and Unfollow.
- **Pause**: stops checking for new episodes; downloaded episodes are kept. **Archive**: archiving a finished show pauses it and puts it under its own filter; "Resume" unarchives it.
- **Following follows your files**: when local files are matched to a show (import, manual matching, or placing them in the library folder) it is followed automatically if it has at most 25 episodes. Longer shows require a download range. Deleting all of a show's files in Manage files also unfollows it when there are no pending downloads.
- **Unfollow**: deletes the show's download tasks, downloaded files, and its registered library videos and subtitles. This can't be undone once confirmed.
- **Import / export**: "Settings → Advanced → Data & diagnostics → Follow list" exports the subscription list as JSON, which can be and imported on another device; shows already being followed are skipped. For a full backup, see [Data and backup](data.en.md#backup-and-migration).
