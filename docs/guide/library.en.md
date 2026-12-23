# Library organization

[简体中文](library.md) · **English** · [All guides](../README.en.md)

These operations apply to Library mode. Streaming caches are temporary. Standalone Android has no media library.

Downloaded episodes are organized automatically into "Settings → Storage → Save location" (the library directory), named according to the conventions common to media servers, so Jellyfin, Emby and Plex can scrape them directly.

## Naming rules

```text
Anime/
├── 葬送的芙莉莲 (2023)/
│   ├── tvshow.nfo
│   ├── .plexmatch
│   ├── Season 01/
│   │   ├── 葬送的芙莉莲 - S01E01.mkv
│   │   └── 葬送的芙莉莲 - S01E02.mkv
│   ├── Season 02/
│   │   └── 葬送的芙莉莲 - S02E01.mkv
│   └── Specials/
└── 学生会也有洞！ (2026)/
    └── Season 01/
        └── 学生会也有洞！ - S01E08.mkv
```

```text
[某字幕组] Sousou no Frieren S2 - 29 [1080p][CHS].mkv
                  ↓ sequel episode number conversion + consistent naming
葬送的芙莉莲 (2023)/Season 02/葬送的芙莉莲 - S02E01.mkv
```

- The **show directory** uses the first season's title and year: `番名 (年份)` (show title (year)).
- **Sequels** go into the first season's directory, split into `Season 02`, `Season 03`…; directory names don't include "Season 2" in the title.
- **Split-cour broadcasts** ("Part 2" etc.) share a season with the first half and continue its episode numbering; releases numbered continuing from season 1 (e.g. S01E14) are matched as well.
- **Movies** sit alongside the TV series in `Series 剧场版/Title (Year)/Title (Year).mkv`. Scan the movie folder as movies or mixed content. Other specials such as OVAs use the series’ `Specials` folder.
- **Standalone works** (such as the separate works in the Dragon Ball franchise) each get their own directory under their own title, rather than being numbered as later seasons.
- `tvshow.nfo` (Bangumi subject ID, plus the TMDB ID when it can be determined) and `.plexmatch` are written into the show directory, so media servers scrape by ID. Check the resulting match.

## Hard links and copying

"Settings → Advanced → Downloads → File organizing":

- **Hard link first** (default, recommended): the library and the download directory share the same data, using no extra space and not affecting seeding. Both must be on the **same partition / mount point**; across disks it falls back to copying automatically.
- **Always copy**: uses double the space.

With "Delete download copy after seeding" on, only files in the download directory that have been organized into the library are deleted; with hard links the library files are unaffected, and with copying this frees the double space.

## Working with media servers

Just point the save location at a directory that Jellyfin / Emby / Plex scans (or a subdirectory of one). On a NAS, point `MEDIA_DIR` at a subdirectory of your video share; see [NAS / Docker deployment](deploy.en.md#laying-out-the-library-directories).

## My Anime

Followed shows and local anime share one page, one card per show: shows you follow that haven't downloaded yet, shows with files you don't follow, and imports that weren't recognized all live here.

- Sort by recently played / recently added / name / size, filter by airing / unfinished / finished; extra filters appear when there are unmatched, missing, errored or archived shows. Search is available. Recently played shows come first.
- A card's top-left corner shows the follow status (following, paused, archived, or an amber "!" for missing episodes or errors), the top-right shows "N new", and the bottom-left shows how far you've watched.
- "All" leaves out archived shows that no longer have files; find them under "Archived".
- **Mark as watched / unwatched**: a single episode or a whole show.
- **Manual matching**: unrecognized shows are labeled "Unmatched"; hover the card and click "Match anime", pick a Bangumi subject, and the card merges into that show in place; the show is followed automatically if it has at most 25 episodes. Longer shows require you to choose a download range. This only changes which show the files belong to, without moving or renaming them.
- **Manage files**: deleting an episode moves the file to the system trash; where there is no trash (web edition, network drives) it is moved to `.aninest-trash/<time>/` under the library, kept for 30 days and restorable during that time. Watch history is kept. Deleting all of a show's files also unfollows it (with [account sync](data.en.md#account-sync) on, your other devices unfollow it too but keep their files); files that merely can't be found on disk (for example an unmounted network drive) don't.
- **Automatic sync**: every time you open the library it syncs in the background, registering files you added manually and flagging files that no longer exist; you're only notified when something changed.

## Import existing shows

"My Anime → Import local anime" lets you choose existing anime folders and registers them in place without moving files. Recognized shows are followed automatically. For shows with more than 25 episodes, select a download range to start following. AniNest downloads the missing episodes in that range. Titles that can't be recognized locally are searched on Bangumi automatically and assigned when the result is unambiguous; uncertain cases (for example several shows with the same name and no year to tell them apart) stay under "Unmatched" for manual matching; after an import the page switches to the "Unmatched" filter automatically. The server edition sees paths inside the container, so directories to import must be mounted into the container first.
