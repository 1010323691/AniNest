# Library organization

[简体中文](library.md) · **English**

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
- **Movies, OVAs** and other spin-offs go into the show directory's `Specials`.
- **Standalone works** (such as the separate works in the Dragon Ball franchise) each get their own directory under their own title, rather than being numbered as later seasons.
- `tvshow.nfo` (Bangumi subject ID, plus the TMDB ID when it can be determined) and `.plexmatch` are written into the show directory, so media servers scrape by ID and don't misidentify it.

## Hard links and copying

"Settings → Advanced → File organizing":

- **Hard link first** (default, recommended): the library and the download directory share the same data, using no extra space and not affecting seeding. Both must be on the **same partition / mount point**; across disks it falls back to copying automatically.
- **Always copy**: uses double the space.

With "Delete download copy after seeding" on, only files in the download directory that have been organized into the library are deleted; with hard links the library files are unaffected, and with copying this frees the double space.

## Working with media servers

Just point the save location at a directory that Jellyfin / Emby / Plex scans (or a subdirectory of one). On a NAS, point `MEDIA_DIR` at a subdirectory of your video share; see [NAS / Docker deployment](deploy.en.md#laying-out-the-library-directories).

## Library page

- Sort by recently played / recently added / name / size, filter by unfinished / finished / unmatched, and search; recently played shows come first, and shows with new episodes get a badge.
- **Mark as watched / unwatched**: a single episode or a whole show.
- **Manual matching**: unrecognized files can be matched to a Bangumi subject with "Match anime"; this only changes which show they belong to, without moving or renaming the files.
- **Manage files**: deleting an episode moves the file to the system trash; where there is no trash (web edition, network drives) it is moved to `.aninest-trash/<time>/` under the library, kept for 30 days and restorable during that time. Watch history is kept.
- **Rescan**: click after adding or removing files manually to sync the library.
- **Check seasons**: lists suspicious files organized into a previous season's directory whose episode number exceeds that season's episode count, with a suggested placement; nothing is moved automatically.

## Import existing shows

"Library → Import local anime" lets you choose existing anime folders and registers them in place without moving files. The server edition sees paths inside the container, so directories to import must be mounted into the container first.
