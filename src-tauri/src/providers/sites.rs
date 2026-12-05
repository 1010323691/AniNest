//! 资源站：由用户自己添加，程序里不内置任何站点地址。
//! 这里只记录常见的公开 RSS 路径格式：用户粘贴站点的任意链接后，按链接格式直接识别，
//! 识别不了就拿示例番名逐个格式试探，能返回 RSS 的就是该站的搜索地址。

use std::sync::Arc;

use regex::Regex;
use serde::{Deserialize, Serialize};
use url::Host;

use super::http::Http;
use super::page_site::PageSite;
use super::rss::{FeedItem, parse_feed};
use crate::core::{AppError, AppResult};

/// 搜索地址里番名的占位符
pub const KEYWORD: &str = "{keyword}";
/// 设置里「全部资源站」的取值
pub const ALL: &str = "all";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum SiteKind {
    /// 按关键字搜索的 RSS
    #[default]
    Search,
    /// 先在站内找到番剧页、核对 Bangumi 条目，再订阅该番剧的 RSS（结果可信）
    BangumiPage,
}

/// 用户添加的资源站
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Site {
    /// 站点主机名，可带端口，存入 `release.site`
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub kind: SiteKind,
    /// 搜索型：带 `{keyword}` 的 RSS 地址；番剧页型：站点根地址
    pub url: String,
    /// 资源多以日文原名发布的站：额外按原名搜一次
    #[serde(default)]
    pub original_name: bool,
    /// 停用的站点保留在列表里，但不参与搜索（旧配置没有这个字段，按启用处理）
    #[serde(default = "enabled_default")]
    pub enabled: bool,
}

fn enabled_default() -> bool {
    true
}

impl Site {
    /// 关键字搜索 RSS 地址
    pub fn search_url(&self, keyword: &str) -> String {
        match self.kind {
            SiteKind::Search => self.url.replace(KEYWORD, &encode(keyword)),
            SiteKind::BangumiPage => format!("{}{BANGUMI_SEARCH}{}", self.url, encode(keyword)),
        }
    }

    /// 该站要搜索的关键字
    pub fn keywords<'a>(&self, keyword: &'a str, original: &'a str) -> Vec<&'a str> {
        let mut list = vec![keyword.trim()];
        if self.original_name && !original.trim().is_empty() && original.trim() != keyword.trim() {
            list.push(original.trim());
        }
        list.retain(|k| !k.is_empty());
        list
    }

    /// 搜索地址的路径格式，用来挑选补充数据里适用于这类站点的搜索词（只看路径，不看站点地址）
    pub fn dialect(&self) -> Option<super::bangumi_data::SearchDialect> {
        use super::bangumi_data::SearchDialect;
        if self.kind != SiteKind::Search {
            return None;
        }
        let path = self.url.split_once("://").map_or(self.url.as_str(), |(_, rest)| rest);
        let path = path.find('/').map_or("", |i| &path[i..]);
        if path.starts_with("/topics/rss/rss.xml?keyword=") {
            Some(SearchDialect::Topics)
        } else if path.starts_with("/rss.xml?keyword=") {
            Some(SearchDialect::RssXml)
        } else {
            None
        }
    }

    /// 站点所在主机，保留 IPv6 方括号，省略端口，用于与种子地址比较主机
    pub fn host(&self) -> Option<String> {
        url::Url::parse(&self.url.replace(KEYWORD, "x"))
            .ok()
            .and_then(|u| u.host_str().map(str::to_ascii_lowercase))
    }
}

/// 番剧页型站点的关键字搜索 RSS 路径
const BANGUMI_SEARCH: &str = "/RSS/Search?searchstr=";
/// 番剧页型站点的特征路径前缀
const BANGUMI_PATHS: [&str; 2] = ["/Home/", "/RSS/"];

/// 常见的搜索 RSS 路径格式，`{keyword}` 为番名；试探时按此顺序，越具体的越靠前
struct Pattern {
    path: &'static str,
    original_name: bool,
}

const PATTERNS: &[Pattern] = &[
    Pattern {
        path: "/topics/rss/rss.xml?keyword={keyword}",
        original_name: false,
    },
    Pattern {
        path: "/rss/magnets.xml?q={keyword}",
        original_name: false,
    },
    Pattern {
        path: "/rss/search/{keyword}",
        original_name: false,
    },
    Pattern {
        path: "/rss-{keyword}.xml",
        original_name: false,
    },
    Pattern {
        path: "/.xml?term={keyword}",
        original_name: false,
    },
    Pattern {
        path: "/?page=rss&q={keyword}&c=1_0&f=0",
        original_name: true,
    },
    Pattern {
        path: "/rss.xml?keyword={keyword}",
        original_name: false,
    },
];

/// 试探用的示例番名：先中文，搜不到再试英文（以原名发布为主的站）
const PROBE_KEYWORDS: [&str; 2] = ["芙莉莲", "Frieren"];
const PROBE_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(20);

/// 路径和查询参数通用的百分号编码（只保留不需转义的字符）
fn encode(s: &str) -> String {
    let mut out = String::with_capacity(s.len() * 3);
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

/// 用户输入的链接：补全协议，取出站点根地址与主机名
fn parse_input(input: &str) -> AppResult<url::Url> {
    let input = input.trim();
    let with_scheme = if input.contains("://") {
        input.to_owned()
    } else {
        format!("https://{input}")
    };
    url::Url::parse(&with_scheme)
        .ok()
        .filter(|u| {
            matches!(u.scheme(), "http" | "https")
                && match u.host() {
                    Some(Host::Ipv4(_) | Host::Ipv6(_)) => true,
                    Some(Host::Domain(h)) => h.contains('.') || h == "localhost",
                    None => false,
                }
        })
        .ok_or_else(|| AppError::validation_t("site", "siteLinkRequired", &[], "请输入资源站的链接，例如 https://站点域名/"))
}

fn origin(u: &url::Url) -> String {
    u.origin().ascii_serialization()
}

fn new_site(u: &url::Url, kind: SiteKind, url: String, original_name: bool) -> Site {
    let host = u.host_str().unwrap_or_default().to_ascii_lowercase();
    let id = match u.port() {
        Some(p) => format!("{host}:{p}"),
        None => host.clone(),
    };
    let name = host.strip_prefix("www.").unwrap_or(&host).to_owned();
    Site {
        id,
        name,
        kind,
        url,
        original_name,
        enabled: true,
    }
}

/// 链接本身就是某种已知格式的 RSS 地址（或番剧页型站点的页面）时直接识别，不联网
pub fn recognize(input: &str) -> AppResult<Option<Site>> {
    let u = parse_input(input)?;
    let base = origin(&u);
    if BANGUMI_PATHS.iter().any(|p| u.path().starts_with(p)) {
        return Ok(Some(new_site(&u, SiteKind::BangumiPage, base, false)));
    }
    for p in PATTERNS {
        if let Some(url) = match_pattern(&u, p.path) {
            return Ok(Some(new_site(&u, SiteKind::Search, format!("{base}{url}"), p.original_name)));
        }
    }
    Ok(None)
}

/// 链接与路径格式对得上时，返回把番名换成占位符后的路径与查询（保留用户链接里的其他筛选参数）
fn match_pattern(u: &url::Url, pattern: &str) -> Option<String> {
    let (path_t, query_t) = pattern.split_once('?').unwrap_or((pattern, ""));
    let path = if let Some((pre, post)) = path_t.split_once(KEYWORD) {
        let re = Regex::new(&format!("^{}([^/]+){}$", regex::escape(pre), regex::escape(post))).ok()?;
        let m = re.captures(u.path())?.get(1)?;
        format!("{}{KEYWORD}{}", &u.path()[..m.start()], &u.path()[m.end()..])
    } else if u.path() == path_t {
        u.path().to_owned()
    } else {
        return None;
    };

    let pairs: Vec<(String, String)> = u.query_pairs().map(|(k, v)| (k.into_owned(), v.into_owned())).collect();
    let mut keyword_param = None;
    for kv in query_t.split('&').filter(|s| !s.is_empty()) {
        let (k, v) = kv.split_once('=').unwrap_or((kv, ""));
        if v == KEYWORD {
            keyword_param = Some(k);
            if !pairs.iter().any(|(pk, _)| pk == k) {
                return None;
            }
        } else if !pairs.iter().any(|(pk, pv)| pk == k && pv == v) {
            return None;
        }
    }
    if pairs.is_empty() {
        return Some(path);
    }
    let mut query = url::form_urlencoded::Serializer::new(String::new());
    for (k, v) in &pairs {
        if Some(k.as_str()) == keyword_param {
            query.append_pair(k, KEYWORD);
        } else {
            query.append_pair(k, v);
        }
    }
    let query = query.finish().replace(&encode(KEYWORD), KEYWORD);
    Some(format!("{path}?{query}"))
}

/// 识别结果
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DetectedSite {
    pub site: Site,
    /// 用示例番名试搜到的条数
    pub items: usize,
    pub keyword: &'static str,
}

/// 资源站搜索与识别
#[derive(Clone)]
pub struct SiteSearch {
    http: Arc<Http>,
}

impl SiteSearch {
    pub fn new(http: Arc<Http>) -> Self {
        Self { http }
    }

    pub fn page_site(&self, site: &Site) -> PageSite {
        PageSite::new(self.http.clone(), &site.url)
    }

    pub async fn search(&self, site: &Site, keyword: &str) -> AppResult<Vec<FeedItem>> {
        let body = self.http.get_text(&site.search_url(keyword)).await?;
        parse_feed(&body)
    }

    async fn try_search(&self, site: &Site, keyword: &str) -> AppResult<Vec<FeedItem>> {
        match tokio::time::timeout(PROBE_TIMEOUT, self.search(site, keyword)).await {
            Ok(r) => r,
            Err(_) => Err(AppError::Network("请求超时".into())),
        }
    }

    /// 试搜条数：中文番名搜不到时再用英文试一次
    async fn sample(&self, site: &Site) -> AppResult<(usize, &'static str)> {
        let mut found = (0, PROBE_KEYWORDS[0]);
        for kw in PROBE_KEYWORDS {
            let n = self.try_search(site, kw).await?.len();
            found = (n, kw);
            if n > 0 {
                break;
            }
        }
        Ok(found)
    }

    /// 由用户粘贴的链接识别资源站：先按链接格式直接识别，再按各种格式试探
    pub async fn detect(&self, input: &str) -> AppResult<DetectedSite> {
        if let Some(site) = recognize(input)? {
            let (items, keyword) = self.sample(&site).await?;
            return Ok(DetectedSite { site, items, keyword });
        }
        let u = parse_input(input)?;
        let base = origin(&u);
        let mut candidates = vec![new_site(&u, SiteKind::BangumiPage, base.clone(), false)];
        candidates.extend(
            PATTERNS
                .iter()
                .map(|p| new_site(&u, SiteKind::Search, format!("{base}{}", p.path), p.original_name)),
        );
        let mut set = tokio::task::JoinSet::new();
        for (i, site) in candidates.iter().enumerate() {
            let (this, site) = (self.clone(), site.clone());
            set.spawn(async move { (i, this.try_search(&site, PROBE_KEYWORDS[0]).await) });
        }
        let mut results: Vec<_> = set.join_all().await;
        results.sort_by_key(|(i, _)| *i);
        let results: Vec<_> = results.into_iter().map(|(_, r)| r).collect();
        // 优先选能搜到结果的格式；都搜不到结果时取第一个返回 RSS 的
        let mut best: Option<(usize, usize)> = None;
        let mut network_only = true;
        for (i, r) in results.iter().enumerate() {
            match r {
                Ok(items) if best.is_none_or(|(_, n)| n == 0 && !items.is_empty()) => best = Some((i, items.len())),
                Ok(_) => {}
                Err(AppError::Network(_)) => {}
                Err(_) => network_only = false,
            }
        }
        match best {
            Some((i, _)) => {
                let site = candidates.swap_remove(i);
                let (items, keyword) = self.sample(&site).await?;
                Ok(DetectedSite { site, items, keyword })
            }
            None if network_only => Err(AppError::Localized {
                code: "network",
                key: "siteUnreachable",
                message: "无法连接这个站点，请检查链接或代理设置".into(),
            }),
            None => Err(AppError::validation_t(
                "site",
                "siteUndetected",
                &[],
                "没有识别出这个站的 RSS 格式。可在站内搜索一部番，把搜索结果页的 RSS 链接粘贴进来",
            )),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn site(input: &str) -> Site {
        recognize(input).expect("valid").expect("recognized")
    }

    #[test]
    fn dialects_follow_rss_paths() {
        use crate::providers::bangumi_data::SearchDialect;
        assert_eq!(
            site("https://a.example.invalid/topics/rss/rss.xml?keyword=x").dialect(),
            Some(SearchDialect::Topics)
        );
        assert_eq!(site("https://c.example.invalid/rss.xml?keyword=x").dialect(), Some(SearchDialect::RssXml));
        assert_eq!(site("www.b.example.invalid/rss-%E8%8A%99.xml").dialect(), None);
    }

    #[test]
    fn recognizes_known_rss_links() {
        let s = site("https://a.example.invalid/topics/rss/rss.xml?keyword=%E8%8A%99%E8%8E%89%E8%8E%B2");
        assert_eq!(s.url, "https://a.example.invalid/topics/rss/rss.xml?keyword={keyword}");
        assert_eq!((s.id.as_str(), s.kind), ("a.example.invalid", SiteKind::Search));

        let s = site("www.b.example.invalid/rss-%E8%8A%99.xml");
        assert_eq!(s.url, "https://www.b.example.invalid/rss-{keyword}.xml");
        assert_eq!(s.name, "b.example.invalid");

        let s = site("https://c.example.invalid/rss/search/frieren");
        assert_eq!(s.url, "https://c.example.invalid/rss/search/{keyword}");

        // 保留用户链接里的其他参数，番名参数换成占位符
        let s = site("https://d.example.invalid/?page=rss&q=Frieren&c=1_0&f=0");
        assert_eq!(s.url, "https://d.example.invalid/?page=rss&q={keyword}&c=1_0&f=0");
        assert!(s.original_name);

        let s = site("http://e.example.invalid:8080/Home/Bangumi/3141");
        assert_eq!(
            (s.url.as_str(), s.kind, s.id.as_str()),
            ("http://e.example.invalid:8080", SiteKind::BangumiPage, "e.example.invalid:8080")
        );
    }

    #[test]
    fn recognizes_ip_literal_sites() {
        let s = site("http://[2001:0DB8:0:0:0:0:0:1]:8080/rss.xml?keyword=x");
        assert_eq!(s.id, "[2001:db8::1]:8080");
        assert_eq!(s.name, "[2001:db8::1]");
        assert_eq!(s.host().as_deref(), Some("[2001:db8::1]"));
        assert_eq!(s.search_url("x"), "http://[2001:db8::1]:8080/rss.xml?keyword=x");

        let s = site("[2001:db8::1]/Home/");
        assert_eq!(s.id, "[2001:db8::1]");
        assert_eq!(s.name, "[2001:db8::1]");
        assert_eq!(s.host().as_deref(), Some("[2001:db8::1]"));
        assert_eq!(s.url, "https://[2001:db8::1]");

        let s = site("http://192.0.2.1/rss.xml?keyword=x");
        assert_eq!(s.id, "192.0.2.1");
        assert_eq!(s.host().as_deref(), Some("192.0.2.1"));
    }

    #[test]
    fn leaves_unknown_links_for_probing() {
        assert!(recognize("https://a.example.invalid/").expect("valid").is_none());
        assert!(recognize("http://[2001:db8::1]:8080/").expect("valid").is_none());
        assert!(recognize("https://a.example.invalid/topics/list?keyword=x").expect("valid").is_none());
        // 缺少必需参数的不算
        assert!(recognize("https://a.example.invalid/?q=x").expect("valid").is_none());
        assert!(recognize("不是链接").is_err());
        assert!(recognize("abc").is_err());
    }

    #[test]
    fn builds_search_urls() {
        let s = site("https://b.example.invalid/rss-x.xml");
        assert_eq!(s.search_url("芙莉莲 S2"), "https://b.example.invalid/rss-%E8%8A%99%E8%8E%89%E8%8E%B2%20S2.xml");
        let s = site("https://d.example.invalid/?page=rss&q=x&c=1_0&f=0");
        assert_eq!(s.search_url("a&b"), "https://d.example.invalid/?page=rss&q=a%26b&c=1_0&f=0");
        let s = site("https://e.example.invalid/RSS/Bangumi?bangumiId=1");
        assert_eq!(s.search_url("x y"), "https://e.example.invalid/RSS/Search?searchstr=x%20y");
        assert_eq!(s.host().as_deref(), Some("e.example.invalid"));
    }

    #[test]
    fn original_name_sites_search_twice() {
        let original_name_site = site("https://d.example.invalid/?page=rss&q=x&c=1_0&f=0");
        assert_eq!(
            original_name_site.keywords("葬送的芙莉莲", "葬送のフリーレン"),
            vec!["葬送的芙莉莲", "葬送のフリーレン"]
        );
        let other = site("https://a.example.invalid/rss.xml?keyword=x");
        assert_eq!(other.keywords("葬送的芙莉莲", "葬送のフリーレン"), vec!["葬送的芙莉莲"]);
    }
}
