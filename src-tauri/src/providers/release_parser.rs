//! 发布标题解析：识别字幕组、番名、集数（或合集范围）、清晰度、字幕语言与形式、编码、来源、版本。
//!
//! 标题格式没有统一规范，这里只做保守识别：无法确定的字段返回 `None`，
//! 由上层规则决定是否采用，避免误下载。

use std::sync::LazyLock;

use regex::Regex;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ParsedResolution {
    #[serde(rename = "2160p")]
    P2160,
    #[serde(rename = "1080p")]
    P1080,
    #[serde(rename = "720p")]
    P720,
}

impl ParsedResolution {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::P2160 => "2160p",
            Self::P1080 => "1080p",
            Self::P720 => "720p",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ParsedSubtitle {
    /// 简体（含简日双语）
    Hans,
    /// 繁体（含繁日双语、Baha 源）
    Hant,
    /// 简繁同时提供（简繁内封、CHS&CHT 等）
    Both,
    /// 标明中文但未区分简繁（中字、中文字幕）
    Chinese,
}

impl ParsedSubtitle {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Hans => "zh-Hans",
            Self::Hant => "zh-Hant",
            Self::Both => "zh-Hans+Hant",
            Self::Chinese => "zh",
        }
    }
}

/// 字幕形式
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SubFormat {
    /// 内封（软字幕，可切换）
    Internal,
    /// 内嵌（硬字幕）
    Embedded,
    /// 外挂字幕文件
    External,
}

impl SubFormat {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Internal => "internal",
            Self::Embedded => "embedded",
            Self::External => "external",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ParsedRelease {
    pub group: Option<String>,
    /// 番剧名（去掉字幕组、集数与各类标签后的部分）
    pub title: Option<String>,
    pub episode: Option<u32>,
    pub resolution: Option<ParsedResolution>,
    pub subtitle: Option<ParsedSubtitle>,
    pub is_batch: bool,
    /// 合集覆盖的集数范围（含两端），如 `[01-12]` → (1, 12)
    pub batch_range: Option<(u32, u32)>,
    pub sub_format: Option<SubFormat>,
    /// "hevc" / "avc"
    pub codec: Option<&'static str>,
    /// "bdrip" / "web-dl" / "webrip" / "baha" / "cr" / "bilibili"
    pub source: Option<&'static str>,
    /// 修正版本号（v2 → 2），无标注为 1
    pub version: u32,
    /// `S02E03` 这类标注里的季号（番名里不会再出现，匹配续作时要单独核对）
    pub season: Option<u32>,
}

/// 解析规则版本：规则变化后递增，已入库的资源会按新规则重新解析
pub const PARSER_VERSION: i64 = 6;

static GROUP: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^\s*[\[【]([^\]】]+)[\]】]").expect("regex"));
static RES_2160: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)2160p|\b4k\b|3840x2160").expect("regex"));
static RES_1080: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)1080p|1920x1080|\bFHD\b").expect("regex"));
static RES_720: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)720p|1280x720").expect("regex"));
static BATCH: LazyLock<Regex> = LazyLock::new(|| {
    // 括号内的范围（[01-12]、[01 - 12 Fin]），或不带空格的范围（ 01-12 、第13-24话）；
    // 「Season 2 - 09」这种带空格的连字符是集数分隔，不是合集
    Regex::new(r"(?i)[\[【(（]\d{1,3}\s*[-~～–—]\s*\d{1,3}(?:\s*(?:fin|end|v\d))?\s*[\]】)）]|(?:^|\s|第)\d{1,3}[-~～–—]\d{1,3}(?:\s*[集话話]|\s|$)|合集|全集|batch|全\d+[集话話]").expect("regex")
});
/// 依次尝试的集数模式，越靠前越可信。
static EPISODES: LazyLock<Vec<Regex>> = LazyLock::new(|| {
    [
        r"^\s*(\d{1,4})(?:\s*v\d)?\s*$",
        r"第\s*(\d{1,4})\s*[集话話]",
        r"[\[【]\s*(\d{1,4})(?:\s*v\d)?\s*(?:END|FIN)?\s*[\]】]",
        r"(?i)\bS\d{1,2}E(\d{1,4})\b",
        r"(?i)\bEP?\s?(\d{1,4})\b",
        r"\s-\s(\d{1,4})(?:\s*v\d)?(?:\s|\[|$)",
        r"\s(\d{1,3})(?:\s*v\d)?\s*[\[【(（]",
    ]
    .iter()
    .map(|p| Regex::new(p).expect("regex"))
    .collect()
});

const HANS_MARKERS: &[&str] = &["简", "簡体", "簡中", "CHS", "GB", "SC", "JPSC", "zh-Hans"];
const HANT_MARKERS: &[&str] = &["繁", "CHT", "BIG5", "TC", "JPTC", "zh-Hant", "Baha"];
const CHINESE_MARKERS: &[&str] = &["中字", "中文", "中日", "汉化", "漢化", "CHN"];

static BATCH_RANGE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)[\[【(（](\d{1,3})\s*[-~～–—]\s*(\d{1,3})(?:\s*(?:fin|end|v\d))?\s*[\]】)）]|(?:^|\s|第)(\d{1,3})[-~～–—](\d{1,3})(?:\s*[集话話]|\s|$)")
        .expect("regex")
});
static BATCH_TOTAL: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"全\s*(\d{1,3})\s*[集话話]").expect("regex"));
static SEASON_EP: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)\bS(\d{1,2})E(\d{1,4})\b").expect("regex"));
/// 明确标注没有中文字幕
const NO_SUB_MARKERS: &[&str] = &["无字幕", "無字幕", "生肉"];
static VERSION: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)\d\s*v(\d)\b|[\[【\s]v(\d)[\]】\s]").expect("regex"));

fn has_word(text: &str, word: &str) -> bool {
    if word.is_ascii() {
        text.split(|c: char| !c.is_ascii_alphanumeric() && c != '-')
            .any(|w| w.eq_ignore_ascii_case(word))
    } else {
        text.contains(word)
    }
}

fn detect_codec(t: &str) -> Option<&'static str> {
    let l = t.to_lowercase();
    if ["hevc", "x265", "h265", "h.265"].iter().any(|w| l.contains(w)) {
        Some("hevc")
    } else if ["avc", "x264", "h264", "h.264"].iter().any(|w| l.contains(w)) {
        Some("avc")
    } else {
        None
    }
}

fn detect_source(t: &str) -> Option<&'static str> {
    let l = t.to_lowercase();
    if ["bdrip", "bd-rip", "bdmv", "blu-ray", "bluray"].iter().any(|w| l.contains(w)) || has_word(t, "BD") {
        Some("bdrip")
    } else if l.contains("web-dl") || l.contains("webdl") {
        Some("web-dl")
    } else if l.contains("webrip") || l.contains("web-rip") {
        Some("webrip")
    } else if has_word(t, "Baha") {
        Some("baha")
    } else if has_word(t, "CR") || l.contains("crunchyroll") {
        Some("cr")
    } else if l.contains("b-global") || l.contains("bilibili") {
        Some("bilibili")
    } else {
        None
    }
}

fn detect_sub_format(t: &str) -> Option<SubFormat> {
    if ["内封", "內封"].iter().any(|w| t.contains(w)) {
        Some(SubFormat::Internal)
    } else if ["外挂", "外掛"].iter().any(|w| t.contains(w)) {
        Some(SubFormat::External)
    } else if ["内嵌", "內嵌"].iter().any(|w| t.contains(w)) {
        Some(SubFormat::Embedded)
    } else {
        None
    }
}

fn detect_batch_range(t: &str) -> Option<(u32, u32)> {
    if let Some(c) = BATCH_RANGE.captures(t) {
        let num = |i: usize, j: usize| c.get(i).or_else(|| c.get(j)).and_then(|m| m.as_str().parse::<u32>().ok());
        let (a, b) = (num(1, 3)?, num(2, 4)?);
        return (a >= 1 && b > a && b - a < 200).then_some((a, b));
    }
    BATCH_TOTAL
        .captures(t)
        .and_then(|c| c[1].parse::<u32>().ok())
        .filter(|n| *n > 1)
        .map(|n| (1, n))
}

pub fn parse_title(title: &str) -> ParsedRelease {
    // 标题末尾带文件后缀（`[GB][4K].torrent`）时去掉，否则后缀会被当成番名
    let title = FILE_SUFFIX.replace(title, "");
    let title = title.as_ref();
    let group = GROUP.captures(title).and_then(|c| c.get(1)).map(|m| m.as_str().trim().to_owned());

    let resolution = if RES_2160.is_match(title) {
        Some(ParsedResolution::P2160)
    } else if RES_1080.is_match(title) {
        Some(ParsedResolution::P1080)
    } else if RES_720.is_match(title) {
        Some(ParsedResolution::P720)
    } else {
        None
    };

    let is_batch = BATCH.is_match(title);
    // 去掉字幕组前缀，避免把组名里的数字当作集数。
    let body = match GROUP.find(title) {
        Some(m) if !title[m.end()..].trim().is_empty() => &title[m.end()..],
        _ => title,
    };
    let explicit = SEASON_EP.captures(body);
    let found = if is_batch {
        None
    } else if let Some(c) = &explicit {
        c[2].parse::<u32>().ok().filter(|n| *n > 0).map(|n| (n, c.get(0).expect("match").start()))
    } else {
        EPISODES.iter().find_map(|re| {
            re.captures_iter(body)
                .filter_map(|c| Some((c.get(1)?.as_str().parse::<u32>().ok()?, c.get(0)?.start())))
                // 排除年份、清晰度等常见误判
                .find(|(n, _)| *n > 0 && *n < 2000 && ![480, 720, 1080].contains(n))
        })
    };
    let episode = found.map(|(n, _)| n);
    let season = explicit.and_then(|c| c[1].parse::<u32>().ok());
    let title = extract_title(body, found.map(|(_, pos)| pos));

    let batch_range = if is_batch { detect_batch_range(body) } else { None };
    let version = VERSION
        .captures(body)
        .and_then(|c| c.get(1).or_else(|| c.get(2)))
        .and_then(|m| m.as_str().parse::<u32>().ok())
        .filter(|v| *v >= 2)
        .unwrap_or(1);

    ParsedRelease {
        group,
        subtitle: detect_subtitle(&subtitle_text(body, found.map(|(_, pos)| pos), title.as_deref())),
        title,
        episode,
        resolution,
        is_batch,
        batch_range,
        sub_format: detect_sub_format(body),
        codec: detect_codec(body),
        source: detect_source(body),
        version,
        season,
    }
}

/// 识别字幕语言时只看标签部分：番名里的「简」「繁」等字不算字幕标注。
/// 有集数时取集数之前的括号标签（番名所在的括号除外）和集数之后的全部内容；
/// 没有集数时去掉番名本身。
fn subtitle_text(body: &str, episode_pos: Option<usize>, title: Option<&str>) -> String {
    let is_title = |s: &str| title.is_some_and(|t| !t.is_empty() && s.split_whitespace().collect::<Vec<_>>().join(" ").contains(t));
    match episode_pos {
        Some(pos) => {
            let head = &body[..pos];
            let mut out: Vec<String> = BRACKETED
                .captures_iter(head)
                .filter_map(|c| c.get(1))
                .map(|m| m.as_str().to_owned())
                .filter(|s| !is_title(s))
                .collect();
            // 集数前不带括号的英文标签（`番名 CHS - 03`）也算；中文单字（简、繁）只认括号里的，避免把番名当标注
            let plain = BRACKETED.replace_all(head, " ");
            out.extend(plain.split_whitespace().filter(|w| w.is_ascii()).map(str::to_owned));
            out.push(body[pos..].to_owned());
            out.join(" ")
        }
        None => {
            let flat = body.split_whitespace().collect::<Vec<_>>().join(" ");
            match title.filter(|t| !t.is_empty()) {
                Some(t) => flat.replacen(t, " ", 1),
                None => flat,
            }
        }
    }
}

static FILE_SUFFIX: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)\.(torrent|mkv|mp4|avi)\s*$").expect("regex"));
static BRACKETED: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[\[【(（]([^\]】)）]*)[\]】)）]").expect("regex"));
/// 方括号内常见的非标题标签
static TAG_LIKE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(?i)^\s*(\d+(\s*v\d)?|\d{3,4}p|4k|web[- ]?(dl|rip)?|bd(rip)?|hevc|avc|x26[45]|aac|flac|mp4|mkv|chs|cht|gb|big5|[简繁][体體中日繁]?[中日]?(双语|雙語|内[封嵌]|內[封嵌]|外挂|外掛)?|.*(字幕|双语|雙語|内封|内嵌|內封|內嵌).*|招募.*|v\d|国漫|國漫|国创|國創|国产|國產|国产动画|国产动漫|日漫|动画|動畫|动漫|動漫|新番|年番|番剧|番劇|[0-9]{1,2}月新番|\d{4}年?[0-9]{1,2}月新番|TV|TVアニメ)\s*$",
    )
    .expect("regex")
});

/// 提取番剧名：取集数标记之前的部分并去掉方括号标签；
/// 对 `[组][番名][01][1080p]` 这类全括号格式，取第一个不像标签的括号内容。
fn extract_title(body: &str, episode_pos: Option<usize>) -> Option<String> {
    let clean = |s: &str| -> String {
        let s = if s.contains(' ') { s.to_owned() } else { s.replace(['_', '.'], " ") };
        s.split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
            .trim_matches(|c: char| " -–—_|/·".contains(c))
            .to_owned()
    };
    let head = episode_pos.map_or(body, |pos| &body[..pos]);
    let plain = clean(&BRACKETED.replace_all(head, " "));
    if !plain.is_empty() && !TAG_LIKE.is_match(&plain) {
        return Some(plain);
    }
    BRACKETED
        .captures_iter(body)
        .filter_map(|c| c.get(1))
        .map(|m| clean(m.as_str()))
        .find(|t| t.chars().count() >= 2 && !TAG_LIKE.is_match(t))
}

fn detect_subtitle(text: &str) -> Option<ParsedSubtitle> {
    if NO_SUB_MARKERS.iter().any(|m| text.contains(m)) {
        return None;
    }
    let has = |markers: &[&str]| markers.iter().any(|m| has_word(text, m));
    let both_explicit = ["简繁", "簡繁", "CHS&CHT", "CHS+CHT", "GB&BIG5", "GB_BIG5"]
        .iter()
        .any(|m| text.to_uppercase().contains(&m.to_uppercase()));
    match (has(HANS_MARKERS), has(HANT_MARKERS)) {
        _ if both_explicit => Some(ParsedSubtitle::Both),
        (true, true) => Some(ParsedSubtitle::Both),
        (true, false) => Some(ParsedSubtitle::Hans),
        (false, true) => Some(ParsedSubtitle::Hant),
        (false, false) if has(CHINESE_MARKERS) => Some(ParsedSubtitle::Chinese),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(t: &str) -> ParsedRelease {
        parse_title(t)
    }

    #[test]
    fn category_tags_and_file_suffix_are_not_titles() {
        let r = p("[GM-Team][国漫][光阴之外][Beyond Time's Gaze][2025][40][GB][4K HEVC 10Bit]");
        assert_eq!(r.title.as_deref(), Some("光阴之外"));
        assert_eq!(r.episode, Some(40));
        assert_eq!(r.resolution, Some(ParsedResolution::P2160));
        assert_eq!(r.subtitle, Some(ParsedSubtitle::Hans));
        let r = p("[GM-Team][国漫][光阴之外][Beyond Time's Gaze][2025][09-22][GB][4K HEVC 10Bit].torrent");
        assert_eq!(r.title.as_deref(), Some("光阴之外"));
        assert!(r.is_batch);
        assert_eq!(r.batch_range, Some((9, 22)));
        let r = p("[GM-Team][国漫][光阴之外][Beyond Time's Gaze][2025][49-50][GB][4K HEVC 10Bit]");
        assert_eq!(r.title.as_deref(), Some("光阴之外"));
        assert_eq!(r.batch_range, Some((49, 50)));
        assert_eq!(r.episode, None);
    }

    #[test]
    fn bracket_style_titles() {
        let r = p("[云光字幕组] 学生会也有洞！ Seitokai ni mo Ana wa Aru! [08][简体双语][1080p]招募翻译");
        assert_eq!(r.group.as_deref(), Some("云光字幕组"));
        assert_eq!(r.episode, Some(8));
        assert_eq!(r.resolution, Some(ParsedResolution::P1080));
        assert_eq!(r.subtitle, Some(ParsedSubtitle::Hans));
        assert!(!r.is_batch);

        let r = p("【喵萌奶茶屋】★10月新番★[学生会也有洞 / Seitokai ni mo Ana wa Aru!][08][1080p][繁日双语]");
        assert_eq!(r.group.as_deref(), Some("喵萌奶茶屋"));
        assert_eq!(r.episode, Some(8));
        assert_eq!(r.subtitle, Some(ParsedSubtitle::Hant));
    }

    #[test]
    fn dash_and_chinese_episode_styles() {
        let r = p("[ANi] 葬送的芙莉莲 - 12 [1080P][Baha][WEB-DL][AAC AVC][CHT][MP4]");
        assert_eq!(r.episode, Some(12));
        assert_eq!(r.subtitle, Some(ParsedSubtitle::Hant));
        assert_eq!(p("[某字幕组] 某番剧 第03话 GB 720P").episode, Some(3));
        assert_eq!(p("[Group] Title S02E05 2160p").episode, Some(5));
        assert_eq!(p("[Group] Title S02E05 2160p").resolution, Some(ParsedResolution::P2160));
    }

    #[test]
    fn version_suffix_is_ignored() {
        assert_eq!(p("[LoliHouse] Title - 07v2 [WebRip 1080p HEVC-10bit AAC][简繁内封字幕]").episode, Some(7));
        assert_eq!(p("[Nekomoe kissaten][Title][07v2][1080p][JPSC]").episode, Some(7));
    }

    #[test]
    fn extracts_show_title() {
        assert_eq!(
            p("[ANi] 葬送的芙莉莲 - 12 [1080P][Baha][WEB-DL][AAC AVC][CHT][MP4]").title.as_deref(),
            Some("葬送的芙莉莲")
        );
        assert_eq!(p("[Nekomoe kissaten][Title Name][07v2][1080p][JPSC]").title.as_deref(), Some("Title Name"));
        assert_eq!(
            p("[云光字幕组] 学生会也有洞！ Seitokai ni mo Ana wa Aru! [08][简体双语][1080p]招募翻译")
                .title
                .as_deref(),
            Some("学生会也有洞！ Seitokai ni mo Ana wa Aru!")
        );
        assert_eq!(p("Show.Name.S01E03.1080p").title.as_deref(), Some("Show Name"));
        assert_eq!(p("我的番剧 第03话").title.as_deref(), Some("我的番剧"));
        assert_eq!(p("[Group] Movie Title [1080p]").title.as_deref(), Some("Movie Title"));
        // 以「简」「繁」开头的番名不能被当成字幕标签
        assert_eq!(p("[Group][简单的番剧][03][简日双语][1080p]").title.as_deref(), Some("简单的番剧"));
        assert_eq!(p("[Group] 繁花 - 05 [繁中][1080p]").title.as_deref(), Some("繁花"));
        assert_eq!(p("[Group][简体][繁花][05]").title.as_deref(), Some("繁花"));
    }

    #[test]
    fn parses_quality_fields_and_batch_ranges() {
        let r = p("[LoliHouse] 某番 - 07v2 [WebRip 1080p HEVC-10bit AAC][简繁内封字幕]");
        assert_eq!(r.subtitle, Some(ParsedSubtitle::Both));
        assert_eq!(r.sub_format, Some(SubFormat::Internal));
        assert_eq!((r.codec, r.source, r.version), (Some("hevc"), Some("webrip"), 2));

        let r = p("[ANi] 某番 - 03 [1080P][Baha][WEB-DL][AAC AVC][CHT][MP4]");
        assert_eq!(r.subtitle, Some(ParsedSubtitle::Hant));
        assert_eq!((r.codec, r.source), (Some("avc"), Some("web-dl")));

        assert_eq!(p("[Group] 某番 [05][简日内嵌][1080p]").subtitle, Some(ParsedSubtitle::Hans));
        assert_eq!(p("[Group] 某番 [05][CHS&CHT][1080p]").subtitle, Some(ParsedSubtitle::Both));
        assert_eq!(p("[Group] 某番 - 05 [中文字幕][1080p]").subtitle, Some(ParsedSubtitle::Chinese));
        assert_eq!(p("[Raws] 某番 - 05 (BS11 1920x1080 x264 AAC)").subtitle, None, "生肉不能被当作中字");
        assert_eq!(p("[SubsPlease] Title - 05 (1080p) [ABCD1234]").subtitle, None, "英字不能被当作中字");

        let r = p("[LoliHouse] 某番 [01-12 Fin][BDRip 1080p HEVC-10bit][简繁内封]");
        assert!(r.is_batch);
        assert_eq!((r.batch_range, r.episode, r.source), (Some((1, 12)), None, Some("bdrip")));
        assert_eq!(p("[Group] 某番 全24集 [1080p]").batch_range, Some((1, 24)));
        assert_eq!(p("[Group] 某番 第13-24话 合集 [1080p]").batch_range, Some((13, 24)));
    }

    /// 2026-12 从 RSS 抓取的真实标题：(标题, 集数, 字幕, 合集范围, 字幕形式, 版本)
    #[test]
    fn real_titles() {
        use ParsedSubtitle::*;
        use SubFormat::*;
        type Case<'a> = (&'a str, Option<u32>, Option<ParsedSubtitle>, Option<(u32, u32)>, Option<SubFormat>);
        let cases: &[Case] = &[
            (
                "[黒ネズミたち] FX 战士久留美 / FX Senshi Kurumi-chan - 10 (CR 1920x1080 AVC AAC MKV)",
                Some(10),
                None,
                None,
                None,
            ),
            (
                "[黒ネズミたち] 青之芦苇 第二季 / Ao Ashi Season 2 - 09 (ABEMA 1920x1080 AVC AAC MKV)",
                Some(9),
                None,
                None,
                None,
            ),
            (
                "[ANi] FX Senshi KURUMICHAN /  FX 战士久留美 - 10 [1080P][Baha][WEB-DL][AAC AVC][CHT][MP4]",
                Some(10),
                Some(Hant),
                None,
                None,
            ),
            (
                "[绿茶字幕组] 魔法少女育成计划 restart / Mahou Shoujo Ikusei Keikaku Restart [09][WebRip][1080p][简日内嵌]",
                Some(9),
                Some(Hans),
                None,
                Some(Embedded),
            ),
            (
                "[绿茶字幕组] 魔法少女育成计划 restart / Mahou Shoujo Ikusei Keikaku Restart [09][WebRip][1080p][繁日内嵌]",
                Some(9),
                Some(Hant),
                None,
                Some(Embedded),
            ),
            (
                "【TSDM字幕组】[与你相恋到生命尽头][1-13][MKV][WebRip][HEVC-10bit 1080p AAC][简繁日内封字幕][Kimi ga Shinu made Koi wo Shitai][Fin]",
                None,
                Some(Both),
                Some((1, 13)),
                Some(Internal),
            ),
            (
                "【TSDM字幕组】[与你相恋到生命尽头][1-13][GB][1080P][MP4][简日双语内嵌][Kimi ga Shinu made Koi wo Shitai][Fin]",
                None,
                Some(Hans),
                Some((1, 13)),
                Some(Embedded),
            ),
            (
                "【TSDM字幕组】[与妳相恋到生命尽头][1-13][BIG5][1080P][MP4][繁日双语内嵌][Kimi ga Shinu made Koi wo Shitai][Fin]",
                None,
                Some(Hant),
                Some((1, 13)),
                Some(Embedded),
            ),
            (
                "[NEST] 侦探已经死了。 第二季 / The Detective Is Already Dead Season 2 - 09 [CR WEB-DL 1080p AVC AAC][简日内封]",
                Some(9),
                Some(Hans),
                None,
                Some(Internal),
            ),
            (
                "【喵萌奶茶屋】[蜂蜜柠檬苏打 / Honey Lemon Soda][05-12][1080p][繁体]",
                None,
                Some(Hant),
                Some((5, 12)),
                None,
            ),
            (
                "【喵萌奶茶屋】[蜂蜜柠檬苏打 / Honey Lemon Soda][05-12][1080p][简体]",
                None,
                Some(Hans),
                Some((5, 12)),
                None,
            ),
            (
                "[jibaketa合成&二次压制][TVB粤语]蓝色管弦乐 / Ao no Orchestra - 06 [粤语+无字幕][WEB 1920x1080 x264 AAC YUE]",
                Some(6),
                None,
                None,
                None,
            ),
            (
                "[TV版&完全无修版] 与暗黑召唤师秘密恋爱中 - 09 [简／繁] (1080p H.264 AAC SRTx2)",
                Some(9),
                Some(Both),
                None,
                None,
            ),
            (
                "[Nix-Raws] 重生者的魔法一定要特别 第二季 / Kikansha no Mahou wa Tokubetsu desu S02E09 [CR WEB-DL 1080p AVC AAC][简繁内封]",
                Some(9),
                Some(Both),
                None,
                Some(Internal),
            ),
            (
                "[LoliHouse] 侦探已经，死了。 第二季 / Tantei wa Mou, Shindeiru. S2 - 09 [WebRip 1080p HEVC-10bit AAC][简繁内封字幕]",
                Some(9),
                Some(Both),
                None,
                Some(Internal),
            ),
            (
                "[桜都字幕组] 不擅交际的未亡人雪女与诅咒戒指 / Hitozukiai ga Nigate na Miboujin no Yukionna-san to Noroi no Yubiwa [07][1080P][简体内嵌]",
                Some(7),
                Some(Hans),
                None,
                Some(Embedded),
            ),
            (
                "[桜都字幕组] 不擅交际的未亡人雪女与诅咒戒指 / Hitozukiai ga Nigate na Miboujin no Yukionna-san to Noroi no Yubiwa [06][1080P][繁体内嵌]",
                Some(6),
                Some(Hant),
                None,
                Some(Embedded),
            ),
            (
                "[桜都字幕组] FX战士久留美 / FX Senshi Kurumi-chan [09][1080P][简繁内封]",
                Some(9),
                Some(Both),
                None,
                Some(Internal),
            ),
            (
                "[Nix-Raws] 魔法骑士雷阿斯 / 魔法骑士レイアース (2026) / Magic Knight Rayearth S01E09 [CR WEB-DL 1080p AVC AAC][简繁内封]",
                Some(9),
                Some(Both),
                None,
                Some(Internal),
            ),
            (
                "[黒ネズミたち] 魔法骑士雷阿斯 / Mahou Kishi Rayearth (2026) - 09 (CR 1920x1080 AVC AAC MKV)",
                Some(9),
                None,
                None,
                None,
            ),
            (
                "[喵萌奶茶屋&LoliHouse] 被放逐的作弊赋予魔法师享受随心所欲的第二人生。 / Chii Fuyo - 09 [WebRip 1080p HEVC-10bit AAC][简繁日内封字幕]",
                Some(9),
                Some(Both),
                None,
                Some(Internal),
            ),
            (
                "[猎户压制部] 装备仔 / Tempal：Item no Chikara [09] [1080p] [繁日内嵌] [2026年10月番]",
                Some(9),
                Some(Hant),
                None,
                Some(Embedded),
            ),
            (
                "[猎户压制部] 青之芦苇 第二季 / Ashi S2 [09] [1080p] [简日内嵌] [2026年10月番]",
                Some(9),
                Some(Hans),
                None,
                Some(Embedded),
            ),
            (
                "【喵萌奶茶屋】★10月新番★[药师少女的独语 / 药屋少女的呢喃 / Kusuriya no Hitorigoto][57][1080p][繁日双语]",
                Some(57),
                Some(Hant),
                None,
                None,
            ),
            (
                "[黒ネズミたち] 黑色五叶草 Season 2 / Black Clover 2nd Season - 179 (ABEMA 1920x1080 AVC AAC MKV)",
                Some(179),
                None,
                None,
                None,
            ),
            (
                "丁丁历险记.2011.满屏版.英语.英文字幕.The.Adventures.of.Tintin.2011.OPEN.MATTE.1080p.WEBRip.x265-LKF.mkv",
                None,
                None,
                None,
                None,
            ),
        ];
        for (title, ep, sub, range, format) in cases {
            let r = p(title);
            assert_eq!(r.episode, *ep, "集数：{title}");
            assert_eq!(r.subtitle, *sub, "字幕：{title}");
            assert_eq!(r.batch_range, *range, "合集：{title}");
            assert_eq!(r.sub_format, *format, "字幕形式：{title}");
        }
    }

    #[test]
    fn batches_have_no_episode() {
        for t in [
            "[LoliHouse] Title [01-12 Fin][WebRip 1080p]",
            "[Group] Title [01~24][合集][1080P]",
            "[Group] Title 全12集 1080p",
        ] {
            let r = p(t);
            assert!(r.is_batch, "{t}");
            assert_eq!(r.episode, None, "{t}");
        }
    }

    #[test]
    fn group_digits_and_resolution_are_not_episodes() {
        assert_eq!(p("[7³ACG] Title [1080p]").episode, None);
        assert_eq!(p("[Group] Title 2026 [1080p]").episode, None);
    }

    #[test]
    fn season_and_subtitle_tags_are_separate_from_title() {
        let r = p("[LoliHouse] Example Show S02E03 [1080p][简体]");
        assert_eq!(r.title.as_deref(), Some("Example Show"));
        assert_eq!(r.season, Some(2));
        assert_eq!(r.episode, Some(3));
        // 番名里的「简」不是字幕标注
        let r = p("[LoliHouse] 简单的番剧 [03][1080p][无字幕]");
        assert_eq!(r.title.as_deref(), Some("简单的番剧"));
        assert_eq!(r.subtitle, None);
        assert_eq!(p("[LoliHouse] 简单的番剧 [03][1080p]").subtitle, None);
        assert_eq!(p("[LoliHouse] 简单的番剧 [03][1080p][繁日双语]").subtitle, Some(ParsedSubtitle::Hant));
        assert_eq!(p("[LoliHouse] 简单的番剧 [01-12][1080p]").subtitle, None);
        assert_eq!(p("[Group] Some Show CHS - 03 [1080p]").subtitle, Some(ParsedSubtitle::Hans));
    }

    #[test]
    fn unknown_fields_stay_none() {
        let r = p("Some random title without markers");
        assert_eq!(
            r,
            ParsedRelease {
                title: Some("Some random title without markers".into()),
                version: 1,
                ..ParsedRelease::default()
            }
        );
    }
}
