//! 番剧页型资源站（用户添加的站点）订阅源。
//! 仅使用公开页面与 RSS：通过站内搜索找到番剧页，并核对其关联的 Bangumi 条目 ID，
//! 确保订阅到的是同一部番剧，而不是名称相近的续作。

use std::sync::{Arc, LazyLock};

use async_trait::async_trait;
use regex::Regex;

use super::http::Http;
use super::rss::{FeedItem, parse_feed};
use super::source::{FeedLocator, SourceProvider};
use crate::core::{AppError, AppResult};

/// 站内搜索结果的缓存时间：新番的番剧页最晚这么久后被找到
const SEARCH_TTL: std::time::Duration = std::time::Duration::from_secs(6 * 3600);

static BANGUMI_LINK: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"/Home/Bangumi/(\d{1,8})").expect("regex"));

pub struct PageSite {
    http: Arc<Http>,
    base: String,
}

impl PageSite {
    pub fn new(http: Arc<Http>, base: &str) -> Self {
        Self {
            http,
            base: base.trim_end_matches('/').to_owned(),
        }
    }

    fn encode(s: &str) -> String {
        url::form_urlencoded::byte_serialize(s.as_bytes()).collect()
    }

    /// 已定位的 RSS 地址是否属于当前设置的站点（用户换了镜像后需要重新定位）
    pub fn owns(&self, url: &str) -> bool {
        url.strip_prefix(&self.base).is_some_and(|rest| rest.starts_with('/'))
    }

    fn candidate_ids(html: &str) -> Vec<String> {
        let mut ids: Vec<String> = Vec::new();
        for c in BANGUMI_LINK.captures_iter(html) {
            let id = c[1].to_owned();
            if !ids.contains(&id) {
                ids.push(id);
            }
        }
        ids.truncate(6);
        ids
    }

    fn links_to_subject(html: &str, bangumi_id: i64) -> bool {
        let needle = format!("bgm.tv/subject/{bangumi_id}");
        html.match_indices(&needle).any(|(i, _)| {
            // 确认 ID 后不是更多数字（避免 12 命中 123）
            !html[i + needle.len()..].starts_with(|c: char| c.is_ascii_digit())
        })
    }
}

#[async_trait]
impl SourceProvider for PageSite {
    async fn locate(&self, bangumi_id: i64, names: &[&str], hint: Option<&str>) -> AppResult<FeedLocator> {
        // 已知站内 ID：直接打开番剧页核对，省去搜索；站点是镜像、ID 不通用或页面还没关联条目时照常搜索
        if let Some(id) = hint.filter(|id| !id.is_empty() && id.bytes().all(|b| b.is_ascii_digit())) {
            match self.http.get_cached(&format!("{}/Home/Bangumi/{id}", self.base), SEARCH_TTL).await {
                Ok(page) if Self::links_to_subject(&page, bangumi_id) => {
                    return Ok(FeedLocator::Feed(format!("{}/RSS/Bangumi?bangumiId={id}", self.base)));
                }
                Ok(_) | Err(AppError::NotFound) => {}
                Err(e) => return Err(e),
            }
        }
        // 关键字默认就是中文名：同一个番名不重复搜索
        let mut searched: Vec<String> = Vec::new();
        for name in names.iter().map(|n| n.trim()).filter(|n| !n.is_empty()) {
            let key = crate::subscription::matching::normalize(name);
            if searched.contains(&key) {
                continue;
            }
            searched.push(key);
            // 搜索结果缓存一段时间：没找到番剧页的订阅不必每轮刷新都重新搜索
            let url = format!("{}/Home/Search?searchstr={}", self.base, Self::encode(name));
            let html = self.http.get_cached(&url, SEARCH_TTL).await?;
            for id in Self::candidate_ids(&html) {
                let page = match self
                    .http
                    .get_cached(&format!("{}/Home/Bangumi/{id}", self.base), std::time::Duration::from_secs(7 * 24 * 3600))
                    .await
                {
                    Ok(page) => page,
                    // 单个候选页失效不影响核对其他候选；站点级网络错误照常返回
                    Err(AppError::NotFound) => continue,
                    Err(e) => return Err(e),
                };
                if Self::links_to_subject(&page, bangumi_id) {
                    return Ok(FeedLocator::Feed(format!("{}/RSS/Bangumi?bangumiId={id}", self.base)));
                }
            }
        }
        let fallback = names.iter().find(|n| !n.trim().is_empty()).copied().unwrap_or_default();
        Ok(FeedLocator::Keyword(fallback.trim().to_owned()))
    }

    async fn fetch(&self, locator: &FeedLocator) -> AppResult<Vec<FeedItem>> {
        let url = match locator {
            FeedLocator::Feed(url) => url.clone(),
            FeedLocator::Keyword(k) => format!("{}/RSS/Search?searchstr={}", self.base, Self::encode(k)),
        };
        let body = self.http.get_text(&url).await?;
        parse_feed(&body)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extracts_unique_bangumi_ids() {
        let html = r#"<a href="/Home/Bangumi/4064">x</a><a href="/Home/Bangumi/4064#583">y</a><a href="/Home/Bangumi/12">z</a>"#;
        assert_eq!(PageSite::candidate_ids(html), vec!["4064", "12"]);
    }

    #[test]
    fn verifies_subject_link_exactly() {
        let page = r#"<a href="https://bgm.tv/subject/554779" target="_blank">"#;
        assert!(PageSite::links_to_subject(page, 554779));
        assert!(!PageSite::links_to_subject(page, 55477));
        assert!(!PageSite::links_to_subject(page, 554778));
    }
}
