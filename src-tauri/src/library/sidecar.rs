//! 番剧目录里的媒体服务器信息文件：`tvshow.nfo`（Jellyfin、Emby、Kodi）与 `.plexmatch`（Plex）。
//! 写明 Bangumi 条目 ID、中文名、原名与开播日；能确定是 TMDB 上整部剧时再写 TMDB ID，
//! 让媒体服务器按 ID 刮削，不再凭番名猜。不改文件夹名，已有的非本程序生成的同名文件不覆盖。

use std::path::Path;

use crate::core::AppResult;

const NFO: &str = "tvshow.nfo";
const PLEXMATCH: &str = ".plexmatch";
/// 本程序生成的文件里的标记：只覆盖、清理带这个标记的文件
const MARK: &str = "AniNest";

/// 写入信息文件所需的番剧信息
pub struct ShowInfo<'a> {
    pub bangumi_id: i64,
    pub title: &'a str,
    pub original: &'a str,
    pub air_date: Option<&'a str>,
    pub tmdb: Option<u64>,
}

fn xml(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

fn nfo(info: &ShowInfo) -> String {
    let mut out = format!(
        "<?xml version=\"1.0\" encoding=\"utf-8\" standalone=\"yes\"?>\n<!-- {MARK}：由程序生成，番剧信息变化时会更新 -->\n<tvshow>\n  <title>{}</title>\n",
        xml(info.title)
    );
    if !info.original.trim().is_empty() && info.original != info.title {
        out.push_str(&format!("  <originaltitle>{}</originaltitle>\n", xml(info.original)));
    }
    if let Some(d) = info.air_date {
        out.push_str(&format!("  <premiered>{}</premiered>\n", xml(d)));
    }
    if let Some(tmdb) = info.tmdb {
        out.push_str(&format!(
            "  <uniqueid type=\"tmdb\" default=\"true\">{tmdb}</uniqueid>\n  <tmdbid>{tmdb}</tmdbid>\n"
        ));
    }
    out.push_str(&format!("  <uniqueid type=\"bangumi\">{}</uniqueid>\n</tvshow>\n", info.bangumi_id));
    out
}

/// Plex 只认 TMDB 等 ID，没有就不写
fn plexmatch(info: &ShowInfo) -> Option<String> {
    let tmdb = info.tmdb?;
    let year = info.air_date.and_then(|d| d.get(..4)).map(|y| format!("year: {y}\n")).unwrap_or_default();
    Some(format!(
        "# {MARK}：由程序生成\ntitle: {}\n{year}tmdbid: {tmdb}\n",
        info.title.replace('\n', " ")
    ))
}

/// 本程序生成的文件（或不存在）才可以写
fn ours_or_absent(path: &Path) -> bool {
    match std::fs::read_to_string(path) {
        Ok(text) => text.contains(MARK),
        Err(e) => e.kind() == std::io::ErrorKind::NotFound,
    }
}

fn write_if_changed(path: &Path, content: &str) -> std::io::Result<()> {
    if std::fs::read_to_string(path).is_ok_and(|old| old == content) || !ours_or_absent(path) {
        return Ok(());
    }
    std::fs::write(path, content)
}

/// 番剧目录已存在时写入或更新信息文件；目录还不存在（还没有整理入库的集）时什么都不做
pub fn write(show_dir: &Path, info: &ShowInfo) -> AppResult<()> {
    if !show_dir.is_dir() {
        return Ok(());
    }
    write_if_changed(&show_dir.join(NFO), &nfo(info))?;
    let plex = show_dir.join(PLEXMATCH);
    match plexmatch(info) {
        Some(content) => write_if_changed(&plex, &content)?,
        // 原先写过、现在不再确定 TMDB ID：删掉，免得留着错的
        None if plex.exists() && ours_or_absent(&plex) => std::fs::remove_file(&plex)?,
        None => {}
    }
    Ok(())
}

/// 目录里只剩本程序生成的信息文件时删掉它们，让空目录能被清理
pub fn clear_if_alone(dir: &Path) {
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    let mut ours = Vec::new();
    for e in entries.flatten() {
        let name = e.file_name();
        let path = e.path();
        if (name == NFO || name == PLEXMATCH) && path.is_file() && ours_or_absent(&path) {
            ours.push(path);
        } else {
            return;
        }
    }
    for p in ours {
        let _ = std::fs::remove_file(p);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn info(tmdb: Option<u64>) -> ShowInfo<'static> {
        ShowInfo {
            bangumi_id: 400602,
            title: "葬送的芙莉莲 & <测试>",
            original: "葬送のフリーレン",
            air_date: Some("2023-09-29"),
            tmdb,
        }
    }

    #[test]
    fn writes_updates_and_respects_user_files() {
        let dir = tempfile::tempdir().unwrap();
        let show = dir.path().join("葬送的芙莉莲 (2023)");
        // 目录还不存在：不创建
        write(&show, &info(Some(209867))).unwrap();
        assert!(!show.exists());
        std::fs::create_dir(&show).unwrap();
        write(&show, &info(Some(209867))).unwrap();
        let nfo = std::fs::read_to_string(show.join(NFO)).unwrap();
        assert!(nfo.contains("<title>葬送的芙莉莲 &amp; &lt;测试&gt;</title>"));
        assert!(nfo.contains("<uniqueid type=\"tmdb\" default=\"true\">209867</uniqueid>"));
        assert!(nfo.contains("<uniqueid type=\"bangumi\">400602</uniqueid>"));
        assert!(std::fs::read_to_string(show.join(PLEXMATCH)).unwrap().contains("tmdbid: 209867"));
        // 不再确定 TMDB ID：删掉 .plexmatch，NFO 只留 Bangumi ID
        write(&show, &info(None)).unwrap();
        assert!(!show.join(PLEXMATCH).exists());
        assert!(!std::fs::read_to_string(show.join(NFO)).unwrap().contains("tmdb"));
        // 用户自己的 NFO 不覆盖，也不清理
        std::fs::write(show.join(NFO), "<tvshow><title>我的</title></tvshow>").unwrap();
        write(&show, &info(Some(1))).unwrap();
        assert_eq!(std::fs::read_to_string(show.join(NFO)).unwrap(), "<tvshow><title>我的</title></tvshow>");
        clear_if_alone(&show);
        assert!(show.join(NFO).exists());
        // 只剩本程序的文件：清掉，目录可删除
        std::fs::remove_file(show.join(NFO)).unwrap();
        std::fs::remove_file(show.join(PLEXMATCH)).unwrap();
        write(&show, &info(Some(1))).unwrap();
        clear_if_alone(&show);
        std::fs::remove_dir(&show).unwrap();
    }
}
