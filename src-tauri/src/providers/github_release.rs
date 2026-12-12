//! 更新说明的唯一来源：GitHub Release 正文里「## 更新内容」下的条目（可另写「## What's New」给英文界面）。
//!
//! 「发现新版本」与升级后的「更新内容」都读这里，发版只需写 Release 正文，不改代码。
//! 发现新版本时就拉取一次并写入本地缓存，所以升级后即使离线也能显示「更新内容」。

use std::time::Duration;

use serde::{Deserialize, Serialize};

use super::http::Http;
use crate::core::AppResult;

const RELEASES_URL: &str = "https://api.github.com/repos/1010323691/AniNest/releases?per_page=30";
const ZH_TITLES: &[&str] = &["更新内容"];
const EN_TITLES: &[&str] = &["What's New", "What’s New"];

#[derive(Deserialize)]
struct Release {
    tag_name: String,
    #[serde(default)]
    body: Option<String>,
    #[serde(default)]
    draft: bool,
    #[serde(default)]
    prerelease: bool,
    published_at: Option<String>,
}

/// 分语言的条目；英文没写时不输出，界面回退到中文
#[derive(Debug, Clone, Default, Serialize, PartialEq)]
pub struct Notes {
    #[serde(rename = "zh-CN")]
    pub zh: Vec<String>,
    #[serde(rename = "en-US", skip_serializing_if = "Vec::is_empty")]
    pub en: Vec<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ReleaseNotes {
    pub version: String,
    /// Release 发布时间（RFC 3339）
    pub date: Option<String>,
    pub notes: Notes,
}

impl ReleaseNotes {
    pub fn notes_json(&self) -> Option<serde_json::Value> {
        serde_json::to_value(&self.notes).ok()
    }
}

/// 按数字比较版本号（忽略 `v` 前缀与预发布后缀）
pub fn version_key(v: &str) -> Vec<u64> {
    let v = v.trim().trim_start_matches('v');
    v.split(['-', '+']).next().unwrap_or("").split('.').map(|n| n.parse().unwrap_or(0)).collect()
}

fn cmp(a: &str, b: &str) -> std::cmp::Ordering {
    let (mut x, mut y) = (version_key(a), version_key(b));
    let len = x.len().max(y.len());
    x.resize(len, 0);
    y.resize(len, 0);
    x.cmp(&y)
}

/// 去掉常见的行内 Markdown：粗体、行内代码、链接只留文字
fn plain(text: &str) -> String {
    let text = text.replace("**", "").replace('`', "");
    let mut out = String::with_capacity(text.len());
    let mut rest = text.as_str();
    while let Some(start) = rest.find('[') {
        let after = &rest[start + 1..];
        match after.find("](").and_then(|mid| after[mid + 2..].find(')').map(|end| (mid, mid + 2 + end))) {
            Some((mid, end)) => {
                out.push_str(&rest[..start]);
                out.push_str(&after[..mid]);
                rest = &after[end + 1..];
            }
            None => break,
        }
    }
    out.push_str(rest);
    out.trim().to_owned()
}

/// 取正文里某个二级标题下的列表条目（直到下一个一、二级标题）
fn section(body: &str, titles: &[&str]) -> Vec<String> {
    let mut inside = false;
    let mut out = Vec::new();
    for line in body.lines() {
        let t = line.trim();
        if let Some(h) = t.strip_prefix("## ") {
            inside = titles.iter().any(|x| h.trim().eq_ignore_ascii_case(x));
            continue;
        }
        if t.starts_with("# ") {
            inside = false;
            continue;
        }
        if inside && let Some(item) = t.strip_prefix("- ").or_else(|| t.strip_prefix("* ")) {
            let item = plain(item);
            if !item.is_empty() {
                out.push(item);
            }
        }
    }
    out
}

pub fn parse_notes(body: &str) -> Notes {
    Notes {
        zh: section(body, ZH_TITLES),
        en: section(body, EN_TITLES),
    }
}

/// Offer only published APKs following the packaging script's filename convention.
#[cfg(target_os = "android")]
pub async fn android_version(http: &Http) -> AppResult<Option<String>> {
    let body = http.get_text(RELEASES_URL).await?;
    let list: Vec<serde_json::Value> = serde_json::from_str(&body)?;
    Ok(list
        .iter()
        .filter_map(|release| {
            if release["draft"] != false || release["prerelease"] != false {
                return None;
            }
            let tag = release["tag_name"].as_str()?;
            let v = tag.trim_start_matches('v');
            if !v.bytes().all(|b| b.is_ascii_digit() || b == b'.') || !cmp(v, env!("CARGO_PKG_VERSION")).is_gt() {
                return None;
            }
            let name = format!("AniNest-{v}-android-arm64.apk");
            release["assets"].as_array()?.iter().any(|a| a["name"] == name).then(|| tag.to_owned())
        })
        .max_by_key(|v| version_key(v)))
}

/// 正式发布（非草稿、非预发布）且写了更新内容的版本，新版本在前
fn parse(json: &str) -> AppResult<Vec<ReleaseNotes>> {
    let releases: Vec<Release> = serde_json::from_str(json)?;
    let mut list: Vec<ReleaseNotes> = releases
        .into_iter()
        .filter(|r| !r.draft && !r.prerelease)
        .map(|r| ReleaseNotes {
            version: r.tag_name.trim_start_matches('v').to_owned(),
            date: r.published_at,
            notes: parse_notes(r.body.as_deref().unwrap_or("")),
        })
        .filter(|r| !r.notes.zh.is_empty() || !r.notes.en.is_empty())
        .collect();
    list.sort_by(|a, b| cmp(&b.version, &a.version));
    Ok(list)
}

/// 读 Release 列表。`fresh` 为真时联网刷新（失败回退缓存）；为假时缓存里已有 `need` 这一版就不联网。
async fn releases(http: &Http, need: &str, fresh: bool) -> AppResult<Vec<ReleaseNotes>> {
    if !fresh
        && let Some((body, _)) = http.cached_row(RELEASES_URL).await
        && let Ok(list) = parse(&body)
        && list.iter().any(|r| cmp(&r.version, need).is_eq())
    {
        return Ok(list);
    }
    if fresh {
        let (body, _) = http.cached_entry(RELEASES_URL, Duration::ZERO, false, || http.get_text(RELEASES_URL)).await?;
        return parse(&body);
    }
    // 缓存里没有这一版：必须联网取到，不能回退到旧缓存，否则离线时会当成「这版没写更新内容」而不再弹
    let body = http.get_text(RELEASES_URL).await?;
    let (body, _) = http.cached_entry(RELEASES_URL, Duration::ZERO, false, || async move { Ok(body) }).await?;
    parse(&body)
}

/// 发现新版本时取它的更新说明，顺带写入缓存供升级后离线使用；取不到返回 None（只是锦上添花）
pub async fn for_version(http: &Http, version: &str) -> Option<ReleaseNotes> {
    match releases(http, version, true).await {
        Ok(list) => list.into_iter().find(|r| cmp(&r.version, version).is_eq()),
        Err(e) => {
            tracing::warn!(error = %e, "读取 Release 更新说明失败");
            None
        }
    }
}

/// `since`（不含）到 `current`（含）之间各版本的更新说明，新版本在前；跨多个版本升级时一并展示。
/// 联网失败且缓存里没有当前版本时返回错误，界面下次启动再试。
pub async fn since(http: &Http, since: Option<&str>, current: &str) -> AppResult<Vec<ReleaseNotes>> {
    let list = releases(http, current, false).await?;
    Ok(filter_since(list, since, current))
}

fn filter_since(list: Vec<ReleaseNotes>, since: Option<&str>, current: &str) -> Vec<ReleaseNotes> {
    list.into_iter()
        .filter(|r| cmp(&r.version, current).is_le() && since.is_none_or(|s| cmp(&r.version, s).is_gt()))
        .collect()
}

/// 远程客户端模式：不依赖本地 SQLite 缓存，直接拉取 GitHub Releases 并按桌面端自身版本筛选
#[cfg(all(feature = "desktop", not(target_os = "android")))]
pub async fn since_direct(client: &reqwest::Client, since: Option<&str>, current: &str) -> AppResult<Vec<ReleaseNotes>> {
    let res = client
        .get(RELEASES_URL)
        .header(reqwest::header::ACCEPT, "application/vnd.github+json")
        .send()
        .await
        .map_err(|e| crate::core::AppError::Network(format!("读取更新说明失败：{e}")))?;
    if !res.status().is_success() {
        return Err(crate::core::AppError::Network(format!("读取更新说明失败（HTTP {}）", res.status().as_u16())));
    }
    let body = res.text().await.map_err(|e| crate::core::AppError::Network(format!("读取更新说明失败：{e}")))?;
    Ok(filter_since(parse(&body)?, since, current))
}

#[cfg(test)]
mod tests {
    use super::*;

    const BODY: &str = "AniNest 0.2.0。\n\n## 更新内容\n\n- 有新版本时**应用内**提示\n- 播放时跳过片头（数据来自 [AniSkip](https://aniskip.com)）\n\n## What's new\n\n* Skip `openings`\n\n## 下载\n\n- 不该被收进来\n";

    #[test]
    fn parses_sections() {
        let n = parse_notes(BODY);
        assert_eq!(n.zh, vec!["有新版本时应用内提示", "播放时跳过片头（数据来自 AniSkip）"]);
        assert_eq!(n.en, vec!["Skip openings"]);
        assert!(parse_notes("## 下载\n- x").zh.is_empty());
    }

    #[test]
    fn filters_and_orders_versions() {
        let json = serde_json::json!([
            { "tag_name": "v0.3.0-beta", "body": "## 更新内容\n- beta", "draft": false, "prerelease": true },
            { "tag_name": "v0.2.0", "body": BODY, "draft": false, "prerelease": false, "published_at": "2026-12-05T00:00:00Z" },
            { "tag_name": "v0.10.0", "body": "## 更新内容\n- ten", "draft": false, "prerelease": false },
            { "tag_name": "v0.1.0", "body": "第一个版本", "draft": false, "prerelease": false }
        ])
        .to_string();
        let list = parse(&json).expect("parse");
        let versions: Vec<_> = list.iter().map(|r| r.version.as_str()).collect();
        assert_eq!(versions, ["0.10.0", "0.2.0"]);
        assert_eq!(serde_json::to_value(&list[0].notes).unwrap(), serde_json::json!({ "zh-CN": ["ten"] }));
    }
}
