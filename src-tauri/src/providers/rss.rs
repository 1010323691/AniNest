//! 通用 RSS 2.0 解析（兼容 `<torrent>` 扩展与常见命名空间字段：种子哈希、大小、Bangumi 条目 ID）。
//! 对外部输入做限制：最多解析 500 条，字段长度截断，链接仅接受 http(s)/magnet。

use std::sync::LazyLock;

use chrono::{DateTime, FixedOffset, NaiveDateTime, Utc};
use quick_xml::Reader;
use quick_xml::events::Event;
use regex::Regex;
use serde::Serialize;

use crate::core::{AppError, AppResult};

const MAX_ITEMS: usize = 500;
const MAX_FIELD_LEN: usize = 1024;

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FeedItem {
    pub guid: String,
    pub title: String,
    pub link: Option<String>,
    /// .torrent 下载地址或 magnet 链接
    pub torrent_url: String,
    /// RSS 声明的活跃做种与下载人数；缺失与明确的零分开处理。
    pub seeds: Option<u32>,
    pub leechers: Option<u32>,
    pub info_hash: Option<String>,
    pub size: Option<u64>,
    pub published_at: Option<DateTime<Utc>>,
    /// 来源自带的 Bangumi 条目 ID，可据此精确确认番剧
    pub bgm_id: Option<i64>,
}

#[derive(Default)]
struct Draft {
    guid: String,
    title: String,
    link: String,
    enclosure_url: String,
    enclosure_len: Option<u64>,
    content_length: Option<u64>,
    pub_date: String,
    torrent_pub_date: String,
    /// 来源直接给出的种子哈希
    hash: String,
    seeds: String,
    leechers: String,
    /// 命名空间字段里的可读大小，如「1.2 GiB」
    size_text: String,
    bgm_id: String,
}

static BTIH: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)(?:btih:|/|hash=|show-)([0-9a-f]{40})(?:\b|\.torrent)").expect("regex"));
/// 部分站点的磁力链接用 Base32 编码的哈希
static BTIH_BASE32: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)btih:([a-z2-7]{32})(?:[^a-z2-7]|$)").expect("regex"));
static HEX40: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)^[0-9a-f]{40}$").expect("regex"));

pub fn parse_feed(xml: &str) -> AppResult<Vec<FeedItem>> {
    let mut reader = Reader::from_str(xml);
    reader.config_mut().trim_text(false);

    let mut items = Vec::new();
    let mut draft: Option<Draft> = None;
    let mut stack: Vec<String> = Vec::new();
    // 根元素是 rss（或 RDF）且有 channel 才算 RSS；返回 200 的 HTML 维护页不能当成空列表
    let mut is_rss = false;

    loop {
        match reader.read_event() {
            Err(e) => return Err(AppError::validation("feed", format!("RSS 格式错误：{e}"))),
            Ok(Event::Eof) => break,
            Ok(Event::Start(e)) => {
                let name = local_name(e.name().as_ref());
                if name == "item" && items.len() < MAX_ITEMS {
                    draft = Some(Draft::default());
                }
                // 有的站点写成 <enclosure ...></enclosure>，属性同样有效
                if let (Some(d), "enclosure") = (draft.as_mut(), name.as_str()) {
                    read_enclosure(d, &e);
                }
                if name == "channel" && matches!(stack.first().map(String::as_str), Some("rss" | "RDF")) {
                    is_rss = true;
                }
                stack.push(name);
            }
            Ok(Event::Empty(e)) => {
                if let (Some(d), "enclosure") = (draft.as_mut(), local_name(e.name().as_ref()).as_str()) {
                    read_enclosure(d, &e);
                }
            }
            Ok(Event::Text(t)) => append_text(&mut draft, &stack, &t.decode().map(|c| c.into_owned()).unwrap_or_default()),
            // 有的站点（kisssub、acgnx）把转义过的 `&amp;` 原样放进 CDATA，按 HTML 实体解一遍
            Ok(Event::CData(t)) => append_text(&mut draft, &stack, &unescape_entities(&String::from_utf8_lossy(t.as_ref()))),
            Ok(Event::GeneralRef(r)) => {
                // 实体引用（&amp; 等）作为文本片段返回
                let name = String::from_utf8_lossy(&r).into_owned();
                let text = match name.as_str() {
                    "amp" => "&".to_owned(),
                    "lt" => "<".to_owned(),
                    "gt" => ">".to_owned(),
                    "quot" => "\"".to_owned(),
                    "apos" => "'".to_owned(),
                    other => r.resolve_char_ref().ok().flatten().map(String::from).unwrap_or_else(|| format!("&{other};")),
                };
                append_text(&mut draft, &stack, &text);
            }
            Ok(Event::End(e)) => {
                let name = local_name(e.name().as_ref());
                stack.pop();
                if name == "item"
                    && let Some(item) = draft.take().and_then(finish)
                {
                    items.push(item);
                }
            }
            Ok(_) => {}
        }
    }
    if !stack.is_empty() {
        return Err(AppError::validation("feed", "RSS 内容不完整"));
    }
    if !is_rss {
        return Err(AppError::validation("feed", "返回的内容不是 RSS（站点可能在维护或地址有误）"));
    }
    Ok(items)
}

fn read_enclosure(d: &mut Draft, e: &quick_xml::events::BytesStart<'_>) {
    for attr in e.attributes().flatten() {
        let value = attr.unescape_value().map(|v| v.into_owned()).unwrap_or_default();
        match attr.key.as_ref() {
            // 磁力链接常带一长串 tracker，超长时只截掉末尾的 tracker，不影响哈希
            b"url" => d.enclosure_url = truncate_url(value),
            b"length" => d.enclosure_len = value.parse().ok(),
            _ => {}
        }
    }
}

/// 链接最长 4 KB；磁力链接超长时在参数边界截断
fn truncate_url(mut s: String) -> String {
    const MAX_URL: usize = 4096;
    if s.len() > MAX_URL {
        let mut end = MAX_URL;
        while !s.is_char_boundary(end) {
            end -= 1;
        }
        let cut = s[..end].rfind("&tr=").filter(|_| s.starts_with("magnet:")).unwrap_or(0);
        if cut == 0 {
            return String::new();
        }
        s.truncate(cut);
    }
    s
}

fn local_name(raw: &[u8]) -> String {
    let s = String::from_utf8_lossy(raw);
    s.rsplit(':').next().unwrap_or_default().to_owned()
}

/// 只解码认识的实体（`&amp;`、`&lt;`、`&#39;`、`&#x27;` 等），单遍处理；裸 `&` 与未知写法原样保留
fn unescape_entities(text: &str) -> std::borrow::Cow<'_, str> {
    if !text.contains('&') {
        return text.into();
    }
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(i) = rest.find('&') {
        out.push_str(&rest[..i]);
        rest = &rest[i..];
        let decoded = rest[1..].find(';').filter(|&end| end <= 10).and_then(|end| {
            let name = &rest[1..=end];
            let c = match name {
                "amp" => Some('&'),
                "lt" => Some('<'),
                "gt" => Some('>'),
                "quot" => Some('"'),
                "apos" => Some('\''),
                "nbsp" => Some(' '),
                _ => name
                    .strip_prefix("#x")
                    .or_else(|| name.strip_prefix("#X"))
                    .and_then(|h| u32::from_str_radix(h, 16).ok())
                    .or_else(|| name.strip_prefix('#').and_then(|d| d.parse().ok()))
                    .and_then(char::from_u32)
                    .filter(|c| !c.is_control()),
            };
            c.map(|c| (c, end + 2))
        });
        match decoded {
            Some((c, len)) => {
                out.push(c);
                rest = &rest[len..];
            }
            None => {
                out.push('&');
                rest = &rest[1..];
            }
        }
    }
    out.push_str(rest);
    out.into()
}

fn append_text(draft: &mut Option<Draft>, stack: &[String], text: &str) {
    let Some(d) = draft.as_mut() else { return };
    let parent = stack.iter().rev().nth(1).map(String::as_str);
    let target = match (stack.last().map(String::as_str), parent) {
        (Some("title"), Some("item")) => &mut d.title,
        (Some("guid"), Some("item")) => &mut d.guid,
        (Some("link"), Some("item")) => &mut d.link,
        (Some("pubDate"), Some("item")) => &mut d.pub_date,
        (Some("pubDate"), Some("torrent")) => &mut d.torrent_pub_date,
        (Some("contentLength" | "fileSize"), Some("torrent" | "item")) => {
            if d.content_length.is_none() {
                d.content_length = text.trim().parse().ok();
            }
            return;
        }
        (Some("infoHash" | "infohash"), Some("item" | "torrent")) => &mut d.hash,
        (Some("seeders" | "seeds"), Some("item" | "torrent")) => &mut d.seeds,
        (Some("leechers"), Some("item" | "torrent")) => &mut d.leechers,
        (Some("size"), Some("item")) => &mut d.size_text,
        (Some("bgmId"), Some("item")) => &mut d.bgm_id,
        _ => return,
    };
    if target.len() < MAX_FIELD_LEN {
        target.push_str(text);
    }
}

fn is_safe_link(url: &str) -> bool {
    url.starts_with("https://") || url.starts_with("http://") || url.starts_with("magnet:?")
}

fn finish(d: Draft) -> Option<FeedItem> {
    let title = d.title.trim().to_owned();
    // 优先 enclosure，其次 link（部分源把 magnet 放在 link 中）
    let torrent_url = [d.enclosure_url.trim(), d.link.trim()]
        .into_iter()
        .find(|u| is_safe_link(u) && (u.starts_with("magnet:") || u.contains(".torrent") || u.contains("/Download/")))
        .or_else(|| Some(d.enclosure_url.trim()).filter(|u| is_safe_link(u)))?
        .to_owned();
    if title.is_empty() {
        return None;
    }
    let info_hash = Some(d.hash.trim())
        .filter(|h| HEX40.is_match(h))
        .map(str::to_owned)
        .or_else(|| {
            [&torrent_url, &d.link, &d.guid]
                .into_iter()
                .find_map(|s| BTIH.captures(s))
                .map(|c| c[1].to_owned())
        })
        .or_else(|| BTIH_BASE32.captures(&torrent_url).and_then(|c| base32_to_hex(&c[1])))
        .map(|h| h.to_ascii_lowercase());
    let guid = if d.guid.trim().is_empty() {
        torrent_url.clone()
    } else {
        d.guid.trim().to_owned()
    };
    let link = Some(d.link.trim().to_owned()).filter(|l| l.starts_with("http"));
    let published_at = parse_rfc2822(&d.pub_date).or_else(|| parse_local_date(&d.torrent_pub_date));

    Some(FeedItem {
        guid,
        title,
        link,
        torrent_url,
        info_hash,
        seeds: d.seeds.trim().parse().ok(),
        leechers: d.leechers.trim().parse().ok(),
        // length="0"/"1" 是占位值，不当作大小
        size: d.content_length.or(parse_size(&d.size_text)).or(d.enclosure_len.filter(|n| *n > 1)),
        published_at,
        bgm_id: d.bgm_id.trim().parse().ok().filter(|id| *id > 0),
    })
}

/// 解析「1.2 GiB」「700 MiB」这类大小
fn parse_size(s: &str) -> Option<u64> {
    let s = s.trim();
    let split = s.find(|c: char| !(c.is_ascii_digit() || c == '.'))?;
    let value: f64 = s[..split].parse().ok()?;
    let unit = match s[split..].trim().to_ascii_lowercase().as_str() {
        "b" | "bytes" => 1u64,
        "kib" | "kb" => 1 << 10,
        "mib" | "mb" => 1 << 20,
        "gib" | "gb" => 1 << 30,
        "tib" | "tb" => 1 << 40,
        _ => return None,
    };
    Some((value * unit as f64) as u64)
}

fn base32_to_hex(s: &str) -> Option<String> {
    let (mut bits, mut acc, mut out) = (0u32, 0u64, String::with_capacity(40));
    for c in s.bytes() {
        let v = match c.to_ascii_uppercase() {
            c @ b'A'..=b'Z' => c - b'A',
            c @ b'2'..=b'7' => c - b'2' + 26,
            _ => return None,
        };
        acc = (acc << 5) | u64::from(v);
        bits += 5;
        while bits >= 4 {
            bits -= 4;
            out.push(char::from_digit(((acc >> bits) & 0xf) as u32, 16)?);
        }
    }
    (out.len() == 40).then_some(out)
}

fn parse_rfc2822(s: &str) -> Option<DateTime<Utc>> {
    DateTime::parse_from_rfc2822(s.trim()).ok().map(|d| d.with_timezone(&Utc))
}

/// 番剧页型站点的时间不带时区，按北京时间处理。
fn parse_local_date(s: &str) -> Option<DateTime<Utc>> {
    let s = s.trim();
    if let Ok(dt) = DateTime::parse_from_rfc3339(s) {
        return Some(dt.with_timezone(&Utc));
    }
    let naive = NaiveDateTime::parse_from_str(s, "%Y-%m-%dT%H:%M:%S%.f").ok()?;
    let cst = FixedOffset::east_opt(8 * 3600)?;
    naive.and_local_timezone(cst).single().map(|d| d.with_timezone(&Utc))
}

#[cfg(test)]
mod tests {
    #[test]
    fn rejects_truncation_after_a_complete_item() {
        let partial = "<rss><channel><item><title>Episode 1</title><enclosure url=\"https://example.test/ep1.torrent\"/></item><item><title>Episode 2";
        assert!(super::parse_feed(partial).is_err());
    }

    use super::*;

    const PAGE_FEED: &str = r#"<?xml version="1.0" encoding="utf-8"?><rss version="2.0"><channel><title>搜索结果</title><link>http://a.example.invalid/RSS/Search</link><description>x</description>
<item><guid isPermaLink="false">[云光字幕组] 学生会也有洞！ [08][简体双语][1080p]</guid><link>https://a.example.invalid/Home/Episode/07d385c0c62528212dd10fe3fcf3604049d6fae7</link><title>[云光字幕组] 学生会也有洞！ [08][简体双语][1080p]</title><description>x[349.4MB]</description><torrent xmlns="https://a.example.invalid/0.1/"><link>https://a.example.invalid/Home/Episode/07d385c0c62528212dd10fe3fcf3604049d6fae7</link><contentLength>366372448</contentLength><pubDate>2026-12-03T13:56:00</pubDate></torrent><enclosure type="application/x-bittorrent" length="366372448" url="https://a.example.invalid/Download/20261203/07d385c0c62528212dd10fe3fcf3604049d6fae7.torrent" /></item>
<item><title>Tom &amp; Jerry - 01 [1080p]</title><link>magnet:?xt=urn:btih:ABCDEF0123456789ABCDEF0123456789ABCDEF01&amp;dn=x</link><pubDate>Thu, 03 Dec 2026 10:00:00 +0000</pubDate></item>
<item><title>bad</title><enclosure url="file:///etc/passwd" /></item>
</channel></rss>"#;

    #[test]
    fn parses_page_site_feed() {
        let items = parse_feed(PAGE_FEED).expect("parse");
        assert_eq!(items.len(), 2, "unsafe item must be dropped");

        let a = &items[0];
        assert_eq!(a.title, "[云光字幕组] 学生会也有洞！ [08][简体双语][1080p]");
        assert!(a.torrent_url.ends_with(".torrent"));
        assert_eq!(a.info_hash.as_deref(), Some("07d385c0c62528212dd10fe3fcf3604049d6fae7"));
        assert_eq!(a.size, Some(366_372_448));
        assert_eq!(a.published_at.expect("date").to_rfc3339(), "2026-12-03T05:56:00+00:00");

        let b = &items[1];
        assert_eq!(b.title, "Tom & Jerry - 01 [1080p]");
        // CDATA 里转义过的实体解一遍，裸 & 原样保留
        let xml = r#"<rss version="2.0"><channel><title>x</title>
<item><title><![CDATA[[LP-Raws&amp;爱恋字幕社] 魔法纪录 [01-12][S1&amp;lt;x&#39;]]]></title><link>magnet:?xt=urn:btih:ABCDEF0123456789ABCDEF0123456789ABCDEF01</link></item>
<item><title><![CDATA[【爱恋&漫猫】【魔法记录】【合集】 R&D &unknown; &]]></title><link>magnet:?xt=urn:btih:ABCDEF0123456789ABCDEF0123456789ABCDEF02</link></item>
</channel></rss>"#;
        let items = parse_feed(xml).unwrap();
        assert_eq!(items[0].title, "[LP-Raws&爱恋字幕社] 魔法纪录 [01-12][S1&lt;x']");
        assert_eq!(items[1].title, "【爱恋&漫猫】【魔法记录】【合集】 R&D &unknown; &");
        assert_eq!(unescape_entities("a&#0;b&#x41;"), "a&#0;bA");
        assert!(b.torrent_url.starts_with("magnet:?"));
        assert_eq!(b.info_hash.as_deref(), Some("abcdef0123456789abcdef0123456789abcdef01"));
        assert!(b.published_at.is_some());
    }

    #[test]
    fn parses_other_site_extensions() {
        let xml = r#"<rss version="2.0" xmlns:ns1="https://b.example.invalid/xmlns/ns1" xmlns:ns2="https://c.example.invalid/xmlns/rss/1.0/" xmlns:torrent="http://xmlns.ezrss.it/0.1/"><channel><title>x</title>
<item><title>[SubsPlease] Sousou no Frieren - 38 (1080p)</title><link>https://b.example.invalid/download/1.torrent</link><guid>https://b.example.invalid/view/1</guid><ns1:infoHash>26D677D7163E1441F8F60BF365E0AC8DBEEDC237</ns1:infoHash><ns1:size>1.5 GiB</ns1:size></item>
<item><title>A - 01</title><link>https://c.example.invalid/release/r1</link><guid>r1</guid><ns2:bgmId>400602</ns2:bgmId><torrent xmlns="https://c.example.invalid/xmlns/0.1/"><contentLength>748349917</contentLength><infohash>ff190fea055214e0d78b33c59f081353aef5b4c0</infohash></torrent><enclosure url="https://c.example.invalid/api/torrent/r1.torrent" length="748349917" type="application/x-bittorrent" /></item>
<item><title>B - 02</title><link>http://d.example.invalid/topics/view/1.html</link><enclosure url="magnet:?xt=urn:btih:RZHII4NSE3RRD233HN3UO3XMPA2AKLN5&amp;dn=" length="1" type="application/x-bittorrent" ></enclosure></item>
<item><title>C - 03</title><link>http://e.example.invalid/show-ff190fea055214e0d78b33c59f081353aef5b4c0.html</link><enclosure url="http://g.example.invalid/?r=down&amp;hash=ff190fea055214e0d78b33c59f081353aef5b4c0" type="application/x-bittorrent" /></item>
<item><title>D - 04</title><link>https://f.example.invalid/t/1</link><enclosure url="https://f.example.invalid/t/1.torrent" type="application/x-bittorrent"/><torrent:contentLength>8198506496</torrent:contentLength></item>
</channel></rss>"#;
        let items = parse_feed(xml).expect("parse");
        assert_eq!(items.len(), 5);
        assert_eq!(items[0].info_hash.as_deref(), Some("26d677d7163e1441f8f60bf365e0ac8dbeedc237"));
        assert_eq!(items[0].size, Some(1_610_612_736));
        assert_eq!(items[1].bgm_id, Some(400602));
        assert_eq!(items[1].info_hash.as_deref(), Some("ff190fea055214e0d78b33c59f081353aef5b4c0"));
        assert_eq!(items[1].size, Some(748_349_917));
        assert_eq!(items[2].info_hash.as_deref(), Some("8e4e8471b226e311eb7b3b77476eec7834052dbd"));
        assert_eq!(items[2].size, None, "占位长度不当作大小");
        assert_eq!(items[3].info_hash.as_deref(), Some("ff190fea055214e0d78b33c59f081353aef5b4c0"));
        assert_eq!(items[4].size, Some(8_198_506_496));
    }

    #[test]
    fn optional_swarm_counts_preserve_zero_and_reject_invalid_values() {
        let items = parse_feed(
            r#"<rss xmlns:nyaa="urn:example"><channel>
            <item><title>A</title><link>magnet:?a</link><nyaa:seeders>0</nyaa:seeders><nyaa:leechers> 5 </nyaa:leechers></item>
            <item><title>B</title><link>magnet:?b</link><torrent><seeds>12</seeds><leechers>-1</leechers></torrent></item>
            <item><title>C</title><link>magnet:?c</link><seeders>?</seeders></item>
        </channel></rss>"#,
        )
        .unwrap();
        assert_eq!((items[0].seeds, items[0].leechers), (Some(0), Some(5)));
        assert_eq!((items[1].seeds, items[1].leechers), (Some(12), None));
        assert_eq!((items[2].seeds, items[2].leechers), (None, None));
    }

    #[test]
    fn long_urls_are_cut_on_char_boundaries() {
        let magnet = format!("magnet:?xt=urn:btih:{}&tr=x&tr={}", "a".repeat(40), "芙".repeat(1500));
        assert!(magnet.len() > 4096 && !magnet.is_char_boundary(4096));
        assert!(truncate_url(magnet).ends_with("&tr=x"));
        assert_eq!(truncate_url(format!("https://x/{}", "芙".repeat(1500))), "");
    }

    #[test]
    fn rejects_malformed_xml() {
        assert!(parse_feed("<rss><channel><item><title>x</item></rss>").is_err());
    }

    #[test]
    fn rejects_html_pages() {
        assert!(parse_feed("<html><head><title>维护中</title></head><body><p>稍后再来</p></body></html>").is_err());
    }

    #[test]
    fn empty_feed_is_ok() {
        assert!(
            parse_feed(r#"<rss version="2.0"><channel><title>x</title></channel></rss>"#)
                .expect("parse")
                .is_empty()
        );
    }
}
