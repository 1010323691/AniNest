//! 发布标题解析：识别字幕组、番名、集数（或合集范围）、清晰度、字幕语言与形式、编码、来源、版本。
//!
//! 标题格式没有统一规范，这里只做保守识别：无法确定的字段返回 `None`，
//! 由上层规则决定是否采用，避免误下载。

use std::borrow::Cow;
use std::sync::LazyLock;

use regex::{Captures, Regex, RegexSet};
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
pub const PARSER_VERSION: i64 = 9;

fn re(pattern: &str) -> Regex {
    Regex::new(pattern).expect("regex")
}

/// 带 `\b` 的模式。Unicode 的 `\b` 会让 regex 在含中文的标题上退回慢速引擎（实测慢约 50 倍），
/// 所以先用 ASCII `\b` 的同一模式否决：这里的 `\b` 都紧挨 ASCII 字母或数字，
/// ASCII 边界成立是 Unicode 边界成立的必要条件，前者不匹配后者一定不匹配，结果不变。
struct Bounded {
    gate: Option<Regex>,
    exact: Regex,
}

impl Bounded {
    fn new(pattern: &str) -> Self {
        let gate = pattern.contains(r"\b").then(|| re(&pattern.replace(r"\b", r"(?-u:\b)")));
        Self { gate, exact: re(pattern) }
    }

    fn may_match(&self, text: &str) -> bool {
        self.gate.as_ref().is_none_or(|g| g.is_match(text))
    }

    fn is_match(&self, text: &str) -> bool {
        self.may_match(text) && self.exact.is_match(text)
    }

    fn captures<'t>(&self, text: &'t str) -> Option<Captures<'t>> {
        self.may_match(text).then(|| self.exact.captures(text)).flatten()
    }

    fn captures_iter<'t>(&self, text: &'t str) -> impl Iterator<Item = Captures<'t>> {
        self.may_match(text).then(|| self.exact.captures_iter(text)).into_iter().flatten()
    }
}

/// 独立的英文词：前后不是英文、数字或连字符（`HEVC-10bit` 里没有 `HEVC` 这个词），不分大小写
fn word(words: &str) -> String {
    format!(r"(?:^|[^0-9A-Za-z-])(?i-u:{words})(?:$|[^0-9A-Za-z-])")
}

/// 开头的字幕组标签：方括号，或只含英文数字的圆括号（`(J2)`、`(ARRaws)`；`(不定期)` 这类中文圆括号是说明）
static GROUP: LazyLock<Regex> = LazyLock::new(|| re(r"^[\s★☆]*(?:[\[【]([^\]】]+)[\]】]|[(（]([A-Za-z0-9][A-Za-z0-9 ._&+-]*)[)）])"));
/// 放在字幕组前面的分类标签（`★【4月新番】★【动漫先锋字幕组】`）
static LEADING_TAG: LazyLock<Regex> = LazyLock::new(|| re(r"^\s*(?:\d{4}年)?\d{1,2}月新番\s*$|^\s*新番\s*$"));
/// 像字幕组名的标签：分类标签之后的括号只有像组名时才当作字幕组，否则多半是番名
static GROUP_LIKE: LazyLock<Regex> = LazyLock::new(|| re(r"(?i)字幕|社|[组組]|raws|sub|team"));
const ZERO_WIDTH: [char; 4] = ['\u{200b}', '\u{200e}', '\u{200f}', '\u{feff}'];
/// 标题末尾的文件后缀（`[GB][4K].torrent`），不去掉会被当成番名
static FILE_SUFFIX: LazyLock<Regex> = LazyLock::new(|| re(r"(?i)\.(torrent|mkv|mp4|avi)\s*$"));
static BRACKETED: LazyLock<Regex> = LazyLock::new(|| re(r"[\[【(（]([^\]】)）]*)[\]】)）]"));

/// 清晰度，按从高到低的顺序取第一个出现的
static RESOLUTIONS: LazyLock<[(ParsedResolution, Regex); 3]> = LazyLock::new(|| {
    [
        (ParsedResolution::P2160, re(r"(?i)2160p|\b4k\b|3840\s*[x×*]\s*2160|_2160\b")),
        (ParsedResolution::P1080, re(r"(?i)1080p|(?:1920|1440)\s*[x×*]\s*1080|\bFHD\b|full\s?hd|_1080\b")),
        (ParsedResolution::P720, re(r"(?i)720p|(?:1280|960)\s*[x×*]\s*720|_720\b")),
    ]
});

/// 合集的集数范围，四种写法各有一对捕获组（起、止集号）：
const RANGE: &str = concat!(
    "(?i)",
    // 括号内：[01-12]、[01 - 12 Fin]、[01-24（全集）]、[01-23+OVA]、[76-87修正合集]、(09-12Fin WEBRIP 1080p)、
    // [1-13&OVA]、[TV 01-27+SP]、[26v2-32]，以及下划线分隔的 [01_13]；范围后紧跟数字或 . : / 的是日期、比例，不算
    r"[\[【(（](?:TV|CH|EP)?\s*(\d{1,3})(?:v\d)?(?:\s*[-~～–—]\s*(\d{1,3})|_(\d{1,2}))(?:[^\]】)）\d\-~～–—.:/][^\]】)）]*)?[\]】)）]",
    // 不带括号、连字符两侧没有空格： 01-12 、第13-24话、_01~23_、EP01-24、EP03-EP05、TV1-49FIN、』13-14『
    // （「Season 2 - 09」这种带空格的连字符是集数分隔，不是合集）
    r"|(?:^|\s|第\s*|_|』|\bEP?|\bTV)(?P<bare>\d{1,3})[-~～–—](?:EP?)?(\d{1,3})(?:\s*[集话話]|\s|$|[\[\]】_+『]|fin)",
    // 紧跟番名、以集/话结尾：某番13-14话、第21&22话、19v2-20话
    r"|\p{Han}(?P<after_title>\d{1,3})(?:v\d)?[-~～–—&＆](\d{1,3})\s*[集话話]",
    // 多集连写：[05v2+06]、 05+06+07
    r"|(?:^|[\[【\s])(\d{2,3})(?:v\d)?(?:\+\d{2,3}(?:v\d)?)*\+(\d{2,3})(?:v\d)?(?:$|[\]】\s])",
);
static BATCH_RANGE: LazyLock<Bounded> = LazyLock::new(|| Bounded::new(RANGE));
/// 不写范围的合集标记；「合集说明」是发布说明，不算
static BATCH_WORD: LazyLock<Bounded> =
    LazyLock::new(|| Bounded::new(r"合集|全集|(?i:batch)|全\d+[集话話]|\d+[集话話]全|(?i:bd-?box|complete\s+series)|(?i:\bS\d{1,2}\s*\+\s*S\d{1,2}\b)"));
static NOT_BATCH: LazyLock<Regex> = LazyLock::new(|| re(r"合集[说說]明"));
static BATCH_TOTAL: LazyLock<Regex> = LazyLock::new(|| re(r"全\s*(\d{1,3})\s*[集话話]|(\d{1,3})\s*[集话話]全"));
/// 没有集号的整季资源：VCB 的 `BDRip [S1 Fin]`、`Aoashi - S01 (CR WEB-DL …)`
static SEASON_PACK: LazyLock<Regex> = LazyLock::new(|| re(r"(?i)\[(?:S\d{1,2}\s+)?Fin\]|\s-\sS\d{1,2}(?:\s|$|[(\[])"));
static SEASON_EP: LazyLock<Regex> = LazyLock::new(|| re(r"(?i)\bS(\d{1,2})E(\d{1,4})(?:v\d)?\b"));
/// 修正版本：紧跟集号的 `07v2`、`第01v2话`，或单独的 `[V2]`、`(v2)`、末尾的 ` v2`、`【第44话V2】`；
/// 后面还有数字、字母或小数点的不是（`v1.0`、`V15498`、`AV1`）
static VERSION: LazyLock<Regex> = LazyLock::new(|| re(r"(?i)(?:\d\s*|^|[^0-9a-z.])v(\d)(?:$|[^0-9a-z.])"));

/// `番名 - 03 [1080p]`：最常见的单集写法
const DASH_EPISODE_PATTERN: &str = r"(?i)\s-\s(\d{1,4})(?:\s*v\d)?(?:\s|\[|$)";
static DASH_EPISODE: LazyLock<Regex> = LazyLock::new(|| re(DASH_EPISODE_PATTERN));

/// 依次尝试的集数模式，越靠前越可信；集号都在第 1 个捕获组。`S01E02` 在此之前单独处理。
/// 集号紧跟番名、中间没有分隔的写法把集号命名为 `after_title`，番名截到集号而不是整个匹配的开头
static EPISODES: LazyLock<Vec<Bounded>> = LazyLock::new(|| {
    [
        // 整个标题只有集号（整理本地文件时的文件名：`05`、`01v2`）
        r"^\s*(\d{1,4})(?:\s*v\d)?\s*$",
        // 第03话、第01v2话、第309(A)集
        r"(?i)第\s*(\d{1,4})(?:\s*v\d)?\s*(?:[(（][A-Z][)）])?\s*[集话話]",
        r"(?i)[\[【]\s*(\d{1,4})(?:\s*v\d)?\s*(?:[_\s]?(?:END|FIN|完))?\s*[\]】]",
        // 豌豆字幕组的「本季集号(总集号)」：[06(54)]
        r"[\[【]\s*(\d{1,4})\s*[(（]\d{1,4}[)）]\s*[\]】]",
        r"[\[【]\s*(\d{1,4})\s*[集话話]\s*[\]】]",
        // [310完整版]、[311被阉割版]
        r"[\[【]\s*(\d{1,4})\s*\p{Han}{0,4}版\s*[\]】]",
        // 『CLANNAD』03『BIG5』、★18★、★22(完)★、『21』
        r"[』★]\s*(\d{1,4})(?:\s*v\d)?\s*(?:[(（]完[)）])?\s*[『★]",
        r"『\s*(\d{1,4})(?:\s*v\d)?\s*』",
        // [11v2+OPED]
        r"(?i)[\[【]\s*(\d{1,4})(?:\s*v\d)?\s*\+\s*(?:OP|ED|SP)\w*\s*[\]】]",
        r"(?i)\bEP?\s?(\d{1,4})\b",
        DASH_EPISODE_PATTERN,
        r"\s(\d{1,3})(?:\s*v\d)?\s*[\[【(（]",
        // 日本台录制：鋼の錬金術師 #15 (D-TBS 1440x1080)
        r"(?:^|\s)#(\d{1,4})(?:\s|$|[(\[（【])",
        // 来自深渊09v2、【轻音少女_第二季_08】
        r"\p{Han}(?P<after_title>\d{1,3})v\d\b",
        r"\p{Han}_(?P<after_title>\d{1,3})(?:v\d)?[\]】]",
        // 集号后跟单集标题：[24 涼宮春日的歎息Ⅴ]、[03 - 总集篇]；后面是英文的多半是数量（[30 CDs]、[3 x DVD9]、[10 bit]）
        r"[\[【]\s*(\d{1,3})\s+[^\]】\d\sA-Za-z][^\]】]*[\]】]",
        // 末尾的两三位集号：CLANNAD ～AFTER STORY～ 21、冷淡的佐藤同学只对我撒娇01
        r"(?:\s|\p{Han})(?P<after_title>\d{2,3})\s*$",
        // 点号分隔：侦探已经死了.第一季.02.中日双语
        r"(?:^|\D)\.(?P<after_title>\d{2,3})\.(?:\D|$)",
    ]
    .iter()
    .map(|p| Bounded::new(p))
    .collect()
});

/// 字幕语言标记，依次为：明确没有中文字幕、明确简繁都有、简体、繁体（含 Baha 源）、未区分简繁的中文
static SUBTITLE: LazyLock<RegexSet> = LazyLock::new(|| {
    RegexSet::new([
        "无字幕|無字幕|生肉".to_owned(),
        r"(?i)简繁|簡繁|CHS&CHT|CHS\+CHT|GB&BIG5|GB_BIG5".to_owned(),
        format!("简|簡|{}", word("CHS|GB|SC|JPSC|zh-Hans")),
        format!("繁|{}", word("CHT|BIG5|TC|JPTC|zh-Hant|Baha")),
        format!("中字|中文|中日|汉化|漢化|多国字幕|多國字幕|{}", word("CHN")),
    ])
    .expect("regex")
});
const CODECS: [&str; 2] = ["hevc", "avc"];
static CODEC: LazyLock<RegexSet> = LazyLock::new(|| RegexSet::new([r"(?i)hevc|x265|h\.?265", r"(?i)avc|x264|h\.?264"]).expect("regex"));
/// 来源，同时出现多个时取靠前的
const SOURCES: [&str; 6] = ["bdrip", "web-dl", "webrip", "baha", "cr", "bilibili"];
static SOURCE: LazyLock<RegexSet> = LazyLock::new(|| {
    RegexSet::new([
        format!("(?i)bdrip|bd-rip|bdmv|blu-ray|bluray|{}", word("BD")),
        "(?i)web-dl|webdl".to_owned(),
        "(?i)webrip|web-rip".to_owned(),
        word("Baha"),
        format!("(?i)crunchyroll|{}", word("CR")),
        "(?i)b-global|bilibili".to_owned(),
    ])
    .expect("regex")
});

/// 第一个命中的模式对应的名称
fn first_match(set: &RegexSet, names: &[&'static str], text: &str) -> Option<&'static str> {
    set.matches(text).iter().next().map(|i| names[i])
}

fn detect_sub_format(t: &str) -> Option<SubFormat> {
    let has = |a: &str, b: &str| t.contains(a) || t.contains(b);
    // 「内挂」是内封的另一种叫法
    if has("内封", "內封") || has("内挂", "內掛") {
        Some(SubFormat::Internal)
    } else if has("外挂", "外掛") {
        Some(SubFormat::External)
    } else if has("内嵌", "內嵌") {
        Some(SubFormat::Embedded)
    } else {
        None
    }
}

fn detect_subtitle(text: &str) -> Option<ParsedSubtitle> {
    let m = SUBTITLE.matches(text);
    let [none, both, hans, hant, chinese] = [0, 1, 2, 3, 4].map(|i| m.matched(i));
    match (hans, hant) {
        _ if none => None,
        _ if both => Some(ParsedSubtitle::Both),
        (true, true) => Some(ParsedSubtitle::Both),
        (true, false) => Some(ParsedSubtitle::Hans),
        (false, true) => Some(ParsedSubtitle::Hant),
        (false, false) => chinese.then_some(ParsedSubtitle::Chinese),
    }
}

/// 不写范围的合集标记（「合集」「全12集」「BD-BOX」「S1+S2」）
fn has_batch_word(title: &str) -> bool {
    if title.contains("合集") {
        BATCH_WORD.is_match(&NOT_BATCH.replace_all(title, ""))
    } else {
        BATCH_WORD.is_match(title)
    }
}

/// 番名在集号（或合集范围）匹配处结束的位置：一般是匹配的开头；
/// 「某番13-14话」「来自深渊09v2」这类紧跟番名的从数字算起，不吃掉番名的最后一个字
fn title_end(c: &Captures) -> usize {
    c.name("after_title").unwrap_or_else(|| c.get(0).expect("match")).start()
}

/// 紧跟在 Season、Part、Vol、Movie、Disc 之后的数字是季数、卷数，不是集号
/// （`Season 3 [BDRip]`、`Vol 4 (BDRip)`、`[Part 1-2]`、`MOVIE 1-3`）。`number` 是这段数字在 `body` 里的位置
fn follows_counter(body: &str, number: usize) -> bool {
    let text = body[..number].trim_end().trim_end_matches('.');
    let before = text.as_bytes();
    ["season", "seasons", "part", "vol", "movie", "disc"]
        .iter()
        .any(|w| before.len() >= w.len() && before[before.len() - w.len()..].eq_ignore_ascii_case(w.as_bytes()))
        || movie_ordinal(&body[..number])
}

/// 剧场版的部数不是集号：`[剧场版][24]`、`剧场版第21部`、`剧场版12`、`[M25]`。`before` 是数字前面的文字
fn movie_ordinal(before: &str) -> bool {
    let trimmed = before.trim_end_matches(|c: char| c.is_whitespace() || "[]【】()（）_-第".contains(c));
    if trimmed.ends_with("剧场版") || trimmed.ends_with("劇場版") {
        return true;
    }
    // 紧贴数字的单独一个 M（前面不是字母或数字）
    let mut rev = before.chars().rev();
    matches!(rev.next(), Some('M' | 'm')) && rev.next().is_none_or(|c| !c.is_alphanumeric())
}

/// 标题明确写了是合集：有集数范围，或「合集」「全集」「BD-BOX」等字样（只有 `[Fin]` 这类整季标记的不算）
pub fn pack_marked(title: &str) -> bool {
    BATCH_RANGE.is_match(title) || has_batch_word(title)
}

/// 合集范围（含两端）：先看 `01-12` 这类写法（`range` 是它在标题里的匹配），没有再看「全24集」
fn batch_range(range: Option<&Captures>, body: &str) -> Option<(u32, u32)> {
    if let Some(c) = range {
        // 命中的那种写法只有它自己的两个捕获组有值
        let mut numbers = c.iter().skip(1).flatten();
        let (first, last) = (numbers.next()?, numbers.next()?);
        let (a, b) = (first.as_str().parse::<u32>().ok()?, last.as_str().parse::<u32>().ok()?);
        return (a >= 1 && b > a && b - a < 200 && !follows_counter(body, first.start())).then_some((a, b));
    }
    let c = BATCH_TOTAL.captures(body)?;
    let total = c.get(1).or_else(|| c.get(2))?.as_str().parse::<u32>().ok()?;
    (total > 1).then_some((1, total))
}

pub fn parse_title(title: &str) -> ParsedRelease {
    // 复制粘贴带进来的零宽字符会让开头的字幕组认不出来，也会混进组名
    let full = if title.contains(ZERO_WIDTH) {
        Cow::Owned(title.replace(ZERO_WIDTH, ""))
    } else {
        Cow::Borrowed(title)
    };
    let full = FILE_SUFFIX.replace(&full, "");
    let full = full.as_ref();
    // 去掉字幕组前缀，避免把组名里的数字当作集数
    let (group, body) = split_group(full);

    // 番名里带「1-2」的单集（`Ranma 1-2 (2024) Season 3 - 01 [1080P]`）：不带括号的范围后面还有「 - 01」时不算合集
    let range = BATCH_RANGE
        .captures(body)
        .filter(|c| c.name("bare").is_none() || !DASH_EPISODE.is_match(&body[c.get(0).expect("match").end()..]));
    // 范围写在开头被当成字幕组的括号里时也算合集，只是取不到范围
    let is_batch = range.is_some() || BATCH_RANGE.is_match(&full[..full.len() - body.len()]) || has_batch_word(full);
    let explicit = SEASON_EP.captures(body);
    // 单集集号及其在标题中的位置
    let found = if is_batch {
        None
    } else if let Some(c) = &explicit {
        c[2].parse::<u32>().ok().filter(|n| *n > 0).map(|n| (n, c.get(0).expect("match").start()))
    } else {
        EPISODES.iter().find_map(|re| {
            re.captures_iter(body)
                .filter_map(|c| {
                    Some((
                        c.get(1).filter(|m| !follows_counter(body, m.start()))?.as_str().parse::<u32>().ok()?,
                        title_end(&c),
                    ))
                })
                // 排除年份、清晰度等常见误判
                .find(|(n, _)| *n > 0 && *n < 2000 && ![480, 720, 1080].contains(n))
        })
    };
    let is_batch = is_batch || (found.is_none() && SEASON_PACK.is_match(body));
    // 番名截到集号为止；合集截到集数范围为止，否则范围和后面的标签都会混进番名
    let cut = found.map(|(_, pos)| pos).or_else(|| range.as_ref().map(title_end));
    let title = extract_title(body, cut);
    let version = VERSION.captures(body).and_then(|c| c[1].parse::<u32>().ok());

    ParsedRelease {
        group,
        subtitle: detect_subtitle(&subtitle_text(body, cut, title.as_deref())),
        title,
        episode: found.map(|(n, _)| n),
        resolution: RESOLUTIONS.iter().find(|(_, re)| re.is_match(full)).map(|(r, _)| *r),
        is_batch,
        batch_range: if is_batch { batch_range(range.as_ref(), body) } else { None },
        sub_format: detect_sub_format(body),
        codec: first_match(&CODEC, &CODECS, body),
        source: first_match(&SOURCE, &SOURCES, body),
        version: version.filter(|v| *v >= 2).unwrap_or(1),
        season: explicit.and_then(|c| c[1].parse::<u32>().ok()),
    }
}

/// 开头的字幕组，以及去掉字幕组（或被跳过的分类标签）之后的部分；后面什么都不剩时保留整个标题。
/// 开头是分类标签（`★【4月新番】★`）时看下一个括号：像组名才当字幕组，否则只跳过标签。
fn split_group(title: &str) -> (Option<String>, &str) {
    fn tag(t: &str) -> Option<(&str, usize)> {
        let c = GROUP.captures(t)?;
        Some((c.get(1).or_else(|| c.get(2))?.as_str(), c.get(0)?.end()))
    }
    let Some((first, mut end)) = tag(title) else { return (None, title) };
    let mut group = Some(first);
    if LEADING_TAG.is_match(first) {
        group = tag(&title[end..]).filter(|(next, _)| GROUP_LIKE.is_match(next)).map(|(next, len)| {
            end += len;
            next
        });
    }
    let body = if title[end..].trim().is_empty() { title } else { &title[end..] };
    (group.map(|g| g.trim().to_owned()), body)
}

/// 识别字幕语言时只看标签部分：番名里的「简」「繁」等字不算字幕标注。
/// 有集数时取集数之前的括号标签（番名所在的括号除外）和集数之后的全部内容；
/// 没有集数时去掉番名本身。
fn subtitle_text(body: &str, cut: Option<usize>, title: Option<&str>) -> String {
    let title = title.filter(|t| !t.is_empty());
    let flatten = |s: &str| s.split_whitespace().collect::<Vec<_>>().join(" ");
    let Some(pos) = cut else {
        let flat = flatten(body);
        return title.map_or(flat.clone(), |t| flat.replacen(t, " ", 1));
    };
    let head = &body[..pos];
    let mut out: Vec<&str> = BRACKETED
        .captures_iter(head)
        .filter_map(|c| Some(c.get(1)?.as_str()))
        .filter(|s| !title.is_some_and(|t| flatten(s).contains(t)))
        .collect();
    // 集数前不带括号的英文标签（`番名 CHS - 03`）也算；中文单字（简、繁）只认括号里的，避免把番名当标注
    let plain = BRACKETED.replace_all(head, " ");
    out.extend(plain.split_whitespace().filter(|w| w.is_ascii()));
    out.push(&body[pos..]);
    out.join(" ")
}

/// 方括号内常见的非标题标签
static TAG_LIKE: LazyLock<Regex> = LazyLock::new(|| {
    re(
        r"(?i)^\s*(\d+(\s*v\d)?|\d{3,4}p|4k|web[- ]?(dl|rip)?|bd(rip|mv)?|第\s*\d+\s*[集话話].*|hevc|avc|x26[45]|aac|flac|mp4|mkv|chs|cht|gb|big5|[简繁][体體中日繁]?[中日]?(双语|雙語|内[封嵌]|內[封嵌]|外挂|外掛)?|.*(字幕|双语|雙語|内封|内嵌|內封|內嵌).*|招募.*|v\d|国漫|國漫|国创|國創|国产|國產|国产动画|国产动漫|日漫|动画|動畫|动漫|動漫|新番|年番|番剧|番劇|(?:\d{2,4}年?)?(?:[0-9]{1,2}|[一二三四五六七八九十]{1,2})月新番|TV|TVアニメ|(?:tv|dvd|hdtv)rip|(?:bd|dvd)?(?:第|全)\S{1,3}[卷巻]|[上中下]集|[前后後]篇|(?:blu-?ray\s*)?(?:bd-?)?box(?:\s*disc)?|disc|vol\.?|ch|ep|sp|part)\s*$",
    )
});

/// 末尾没有闭合的最外层括号的位置（`[番名(别名) 11-12话` → `[` 的位置）
fn unclosed_bracket(s: &str) -> Option<usize> {
    let mut open = Vec::new();
    for (i, c) in s.char_indices() {
        match c {
            '[' | '【' | '(' | '（' => open.push(i),
            ']' | '】' | ')' | '）' => {
                open.pop();
            }
            _ => {}
        }
    }
    open.first().copied()
}

/// 整理番名：合并空白，没有空格时把 `_`、`.` 当分隔符，去掉两端的标点与半个括号（集号在括号里时会剩下）
fn clean(s: &str) -> String {
    let punctuated = !s.contains(' ');
    let mut out = String::with_capacity(s.len());
    for part in s
        .split(|c: char| c.is_whitespace() || (punctuated && matches!(c, '_' | '.')))
        .filter(|p| !p.is_empty())
    {
        if !out.is_empty() {
            out.push(' ');
        }
        out.push_str(part);
    }
    out.trim_matches(|c: char| " -–—_|/·[]【】★☆＊●".contains(c)).to_owned()
}

/// 单独写的季数：`第二季`、`第3期`、`Season 2`、`S2`、`2nd Season`
static SEASON_TAG: LazyLock<Regex> =
    LazyLock::new(|| re(r"(?i)^\s*(?:第\s*[一二三四五六七八九十\d]+\s*[季期]|Season\s*\d{1,2}|S\d{1,2}|\d(?:st|nd|rd|th)\s+Season)\s*$"));

/// 括号以外的文字。`keep_names` 时属于番名的括号内容也留下：单独写的季数（`一拳超人(第三季)`），
/// 以及后面直接跟着文字的【】（`【我推的孩子】第三季`、`用【循环利息】强制收回借出的魔力`；
/// 排在末尾或后面还是括号的【】是标签）
fn outside_brackets(s: &str, keep_names: bool) -> String {
    let text = BRACKETED.replace_all(s, |c: &Captures| {
        let (whole, inner) = (c.get(0).expect("match"), &c[1]);
        let followed_by_text = || s[whole.end()..].trim_start().chars().next().is_some_and(|ch| !"[【(（".contains(ch));
        let keep = keep_names && (SEASON_TAG.is_match(inner) || (whole.as_str().starts_with('【') && !TAG_LIKE.is_match(inner) && followed_by_text()));
        if keep { format!(" {inner} ") } else { " ".to_owned() }
    });
    clean(&text)
}

/// 提取番剧名：取集数标记之前的部分并去掉方括号标签；
/// 对 `[组][番名][01][1080p]` 这类全括号格式，取第一个不像标签的括号内容，后面紧跟的季数括号一并带上。
fn extract_title(body: &str, cut: Option<usize>) -> Option<String> {
    let usable = |t: &String| !t.is_empty() && !TAG_LIKE.is_match(t);
    // 括号外本身有番名时才留下属于番名的括号；否则（`★4月新番【番名】【01】`）括号是一个个标签，走下面的全括号格式
    let outside_brackets = |s: &str| {
        let plain = Some(outside_brackets(s, false)).filter(usable)?;
        Some(if s.contains(['【', '(', '（']) { outside_brackets(s, true) } else { plain })
    };
    let head = cut.map_or(body, |pos| &body[..pos]);
    // 集号在括号中间时（[小凉宫春日的忧郁15-16话]、Magia Record [S2+S3 01-12]）括号前的部分优先，
    // 没有才用括号里集号前的残片，且残片不能是标签（[BD第四卷10-12话]、[上集(88-90)]）
    let candidates = match unclosed_bracket(head) {
        Some(i) => [outside_brackets(&head[..i]), Some(clean(&head[i..]))],
        None => [outside_brackets(head), None],
    };
    candidates.into_iter().flatten().find(usable).or_else(|| {
        let mut brackets = BRACKETED.captures_iter(body).filter_map(|c| c.get(1)).peekable();
        let name = brackets
            .by_ref()
            .map(|m| clean(m.as_str()))
            .find(|t| t.chars().count() >= 2 && !TAG_LIKE.is_match(t))?;
        // [金牌得主][第二季][06]：季数不带上的话会被当成第一季
        Some(match brackets.peek().filter(|m| SEASON_TAG.is_match(m.as_str())) {
            Some(season) => format!("{name} {}", season.as_str().trim()),
            None => name,
        })
    })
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

    /// 2026-12 用 8 个资源站抓取 10 部番时漏判的写法
    #[test]
    fn more_real_title_styles() {
        // 集号
        let r = p("【豌豆字幕组】[药屋少女的呢喃（药师少女的独语）/ Kusuriya no Hitorigoto S3][06(54)][简体][1080P][MP4]");
        assert_eq!((r.episode, r.is_batch), (Some(6), false));
        assert_eq!(
            p("【命运石之门Steins;Gate】【24_END】【TSDM字幕组】【BIG5繁体】【480P】【PC&PSP兼容MP4】").episode,
            Some(24)
        );
        assert_eq!(
            p("[天使字幕組][AngelSub][涼宮春日的憂鬱2009][24 涼宮春日的歎息Ⅴ][848x480][BIG5][RV10][RMVB]").episode,
            Some(24)
        );
        assert_eq!(p("[Group] 某番 [10 bit HEVC][1080p]").episode, None, "10 bit 不是集号");
        let r = p("【喵萌奶茶屋】★4月新番★[シュタインズ・ゲート ゼロ/命運石之門 0/Steins;Gate 0][23][BIG5][720P]（合集說明）");
        assert_eq!((r.episode, r.is_batch), (Some(23), false), "合集说明不是合集");
        // 合集范围
        assert_eq!(
            p("【动漫国字幕组】★04月新番[命运石之门STEINS;GATE][01-24（全集）][848x480][简体][RMVB]").batch_range,
            Some((1, 24))
        );
        assert_eq!(
            p("【愛戀字幕社】[命運石之門0][Steins;Gate0][01-23+OVA][HEVC][繁日雙語][1080P]").batch_range,
            Some((1, 23))
        );
        assert_eq!(
            p("[豌豆字幕组&LoliHouse] 进击的巨人 / Shingeki no Kyojin [76-87修正合集][WebRip 1080p HEVC-10bit AAC][简繁内封字幕][fin]").batch_range,
            Some((76, 87))
        );
        assert_eq!(
            p("【华盟字幕社】[2月新番][小凉宫春日的忧郁13-14话+Nyoron☆小鹤屋学姐07话][RMVB][YouTube放送源]").batch_range,
            Some((13, 14))
        );
        assert_eq!(
            p("[TVB-J2] 涼宮春日的憂鬱 The Melancholy of Suzumia Haruhi 第 01-07 話 AVI 外掛繁體字幕").batch_range,
            Some((1, 7))
        );
        // 清晰度
        assert_eq!(
            p("【极影字幕社】 ★10月新番 【进击的巨人 最终季】【Shingeki no Kyojin The Final Season】【12】GB MP4_720").resolution,
            Some(ParsedResolution::P720)
        );
        assert_eq!(
            p("[4月新番][凉宫春日的忧郁2009][第08话][FULLHD][x264][MKV][华盟字幕]").resolution,
            Some(ParsedResolution::P1080)
        );
        // 字幕
        assert_eq!(
            p("乱世千金倪亚．利斯顿「凶乱令嬢ニア・リストン」Nia Liston The Merciless Maiden S01E09 1080p 多国字幕").subtitle,
            Some(ParsedSubtitle::Chinese)
        );
        // 字幕组
        assert_eq!(
            p("(J2) 凉宫春日的忧郁 Suzumiya Haruhi no Yuutsu 第01话 576p MKV 港/日配音 外挂繁体字幕")
                .group
                .as_deref(),
            Some("J2")
        );
        assert_eq!(
            p("(不定期) 涼宮春日的憂鬱粵語配音版 第01話 (XviD 1024x576i AC3x2 內掛字幕，已除廣告)").group,
            None
        );
        let r = p("★【4月新番】★【动漫先锋字幕组】【凉宫春日的忧郁·2009】【第12话：无限的八月】【RMVB】");
        assert_eq!(
            (r.group.as_deref(), r.episode, r.title.as_deref()),
            (Some("动漫先锋字幕组"), Some(12), Some("凉宫春日的忧郁·2009"))
        );
        let r = p("[4月新番][凉宫春日的忧郁2009][第08话][FULLHD][x264][MKV][华盟字幕]");
        assert_eq!((r.group, r.episode, r.title.as_deref()), (None, Some(8), Some("凉宫春日的忧郁2009")));
        assert_eq!(
            p("[千夏字幕組][孤獨搖滾!_BOCCHI THE ROCK!][第01話][1080p_AVC][繁體]").title.as_deref(),
            Some("孤獨搖滾!_BOCCHI THE ROCK!")
        );
    }

    #[test]
    fn old_show_and_batch_title_styles() {
        let ep = |t: &str| p(t).episode;
        // 单集：录制台标号、括号里的「N话」、『』与★分隔、番名紧跟集号、下划线、末尾裸集号、集号+OP/ED
        assert_eq!(ep("[Fresh-Raws] [090510] 鋼の錬金術師 -FULLMETAL ALCHEMIST- #06 (D-TBS 1440x1080).ts"), Some(6));
        assert_eq!(ep("[FLsnow] [雪飘面包房][FLsnow][CLANNAD After Story][04话][简体Rmvb][640*480]"), Some(4));
        assert_eq!(ep("『月光恋曲字幕社&凯神字幕团』●『CLANNAD~AFTER~STORY』03『BIG5』RMVB 640*480"), Some(3));
        assert_eq!(ep("六四位元字幕组★金牌得主 第二季 Medalist 2★18★1920x1080★AVC AAC MP4★繁体中文"), Some(18));
        assert_eq!(ep("来自深渊09v2 [iQIYI] (1080P/720P x264-Hi444P10 AAC 简体中文&日文字幕)"), Some(9));
        assert_eq!(ep("【OTL字幕组】【轻音少女_第二季_08】【848×480】【RMVB】"), Some(8));
        assert_eq!(ep("【绝望御宅千夏字幕组】CLANNAD ～AFTER STORY～ 21"), Some(21));
        assert_eq!(
            ep("[自压][KTXP&SOSG][化物语_bakemonogatari][BDRIP][11v2+OPED][GB][AVC_AAC_480P]附网盘分流"),
            Some(11)
        );
        assert_eq!(ep("[KIDFansClub][Steins_Gate][命运石之门_星尘的二连音][CH_01]"), None, "广播剧章节号不是集号");
        assert_eq!(ep("[手机大字幕]凉宫春日的忧郁2009[Suzumiya_Haruhi_no_Yuuutsu_2]"), None);
        assert_eq!(
            ep("动漫之家[DmzJ字幕组][7月新番][Bakemonogatari_化物语][13][848_480][rmvb]"),
            Some(13),
            "848_480 是分辨率"
        );
        // 合集范围
        let range = |t: &str| p(t).batch_range;
        for (title, expected) in [
            (
                "[爱恋&漫猫字幕组] 魔法纪录 魔法少女小圆外传 最终季 浅梦之晓/Magia Record (09-12Fin WEBRIP 1080p AVC AAC 2022年4月 简中)",
                (9, 12),
            ),
            ("【华盟字幕社&元古I.G部落】[4月新番][K-ON!!][轻音少女2][GB][05v2+06][RMVB]", (5, 6)),
            ("【极影字幕社&SOSG字幕团】★ 化物语 05+06+07 GB PSPAVC MP4 720x480", (5, 7)),
            ("【漫猫字幕组】[紫罗兰永恒花园/京紫][Violet_Evergarden][01_13][简体][720P][HEVC]", (1, 13)),
            ("[天香小筑&樱花飞舞][钢之炼金术师 Fullmetal Alchemist][1280X720][MKV][26v2-32][JP&CN]", (26, 32)),
            (
                "[转][Kirion-raws] 紫羅蘭永恒花園 / ヴァイオレット・エヴァーガーデン[1-13&OVA][BD][720P]",
                (1, 13),
            ),
            ("[SyncRajo]_Clannad_-_01~23_[BD_1920x1080_x264_10bit_AAC][Sub_Esp][MP4]", (1, 23)),
            (
                "[Skytree][钢之炼金术师][FullMetal_Alchemist][51集全][GB_JP][X264_AAC][528P][DVDRIP][MP4]",
                (1, 51),
            ),
            ("[VCB-S&philosophy-raws][轻音少女 第二季][K-ON!!][TV 01-27+SP][BDRIP][1080p 10bit]", (1, 27)),
            ("[skytree][Clannad第一季][01-22 SP1、2][BDRIP][GB_JP][X264_AAC][720P]", (1, 22)),
            ("[WZF]Clannad_-_Capitulo_08-09[BDrip][X264-AAC][1920x1080][Sub_Esp]", (8, 9)),
            ("K-ON!! 轻音少女 1-26Fin. 720p MKV+ASS", (1, 26)),
            (
                "[御宅千夏][魔法少女小圆][Puella_Magi_Madoka_Magica][11-12_ver.2][1280X720][X264_AAC][GB]",
                (11, 12),
            ),
            ("[Fatum Fatalis] 迷宫饭 / ダンジョン飯 / Dungeon Meshi (BD REENCODE EP01-24+SP Fin)", (1, 24)),
        ] {
            assert_eq!(range(title), Some(expected), "{title}");
        }
        assert!(p("[Seed-Raws] 來自深淵 Made in Abyss - BD-BOX (BD 720p AVC AAC).mp4 [溫馨]").is_batch);
        assert!(p("Clannad S01+S02 GerSub 1080p BluRay x264").is_batch);
        assert!(!p("[Group] Show [24-01-05][1080p]").is_batch, "日期不是合集");
        // 合集的番名截到集数范围为止，括号残片是标签时用前面的番名
        let r = p("【极影字幕社】★紫罗兰 · 永恒花园 01-13 合集 GB 1080P BDRip MP4");
        assert_eq!((r.title.as_deref(), r.subtitle), (Some("紫罗兰 · 永恒花园"), Some(ParsedSubtitle::Hans)));
        assert_eq!(
            p("【华盟字幕社&元古I.G部落】[K-ON!!][轻音少女2][BDRip][1080p][BD第四卷10-12话+特典][简繁日外挂字幕]")
                .title
                .as_deref(),
            Some("K-ON!!")
        );
        assert_eq!(
            p("【SOSG字幕团】★[凉宫春日酱的忧郁(小凉宫春日的忧郁) 11-12话][鹤屋和熏干酪 06话][RMVB]")
                .title
                .as_deref(),
            Some("凉宫春日酱的忧郁(小凉宫春日的忧郁)")
        );
        assert_eq!(
            p("【雪酷字幕組】★一月新番【魔法少女Madoka★Magica 魔法少女小圓】第01-12話 完結合集 简繁外挂字幕")
                .title
                .as_deref(),
            Some("魔法少女Madoka★Magica 魔法少女小圓")
        );
        assert_eq!(
            p("【月光恋曲】★[CLANNAD～AFTER STORY～][01][夏末的别离][RMVB V2]").title.as_deref(),
            Some("CLANNAD～AFTER STORY～")
        );
        // 清晰度
        assert_eq!(
            p("【OUR字幕组】【钢之炼金术师 Fullmetal Alchemist】【16】【1280*720】【RMVB】").resolution,
            Some(ParsedResolution::P720)
        );
        assert_eq!(
            p("[Fresh-Raws] 鋼の錬金術師 #06 (D-TBS 1440x1080).ts").resolution,
            Some(ParsedResolution::P1080)
        );
    }

    #[test]
    fn current_season_title_styles() {
        let ep = |t: &str| p(t).episode;
        // SxxEyy 后紧跟版本号、大写 V
        let r = p("[Gecko] Chocotto Yabacity - S01E02v2 (ちょこっとヤバシティ) [YTB.WEB-DL 1080P AVC, Opus][6795FB1A]");
        assert_eq!((r.episode, r.season, r.version), (Some(2), Some(1), 2));
        assert_eq!(
            ep("[沸班亚马制作组] 龙珠超 比鲁斯 - 01V2 [IQIYI WebRip 2160p H265 Veryslow AAC][简繁内封字幕]"),
            Some(1)
        );
        assert_eq!(ep("【神奇字幕组】【KERORO军曹】【第309(A)集】【720p】【简体】【R10】"), Some(309));
        assert_eq!(ep("[X2字幕组][Keroro_Gunsou][Keroro军曹][311被阉割版][480P][BIG5][RMVB]"), Some(311));
        assert_eq!(ep("【星塔汉化组】冷淡的佐藤同学只对我撒娇01"), Some(1));
        assert_eq!(ep("侦探已经死了.第一季.02.中日双语.HDTV.720P.甜饼字幕组.mp4"), Some(2));
        assert_eq!(
            ep("[JMAX] [2026.10.07] TVアニメ「凶乱令嬢ニア・リストン」OPテーマ「リスポーン!!」 [FLAC 48kHz/24bit]"),
            None,
            "日期不是集号"
        );
        assert_eq!(ep("[Group] Show [10月新番][03][1080p]"), Some(3));
        // 合集
        let range = |t: &str| p(t).batch_range;
        assert_eq!(range("【神奇字幕组】【新KERORO军曹】【第21&22话】【简体】【720P】【MP4】"), Some((21, 22)));
        assert_eq!(range("[RAW无字幕][keroro小隊][Keroro军曹][213+214][RMVB]"), Some((213, 214)));
        assert_eq!(range("[TVB] Keroro 軍曹 [第五輯] [CH210-211] [粵] [TV-RMVB]"), Some((210, 211)));
        assert_eq!(
            range("[Centaurea-Raws] 魔法騎士レイアース 北米版 (Magic Knight Rayearth 1994) TV1-49FIN BDRip 1440X1080 X265"),
            Some((1, 49))
        );
        // 没写集号的整季资源
        assert!(p("[VCB-Studio] 乡下大叔成为剑圣 / Katainaka no Ossan, Kensei ni Naru 10-bit 1080p HEVC BDRip [S1 Fin]").is_batch);
        assert!(p("[WeebPinn] Aoashi - S01 (CR WEB-DL 1080p H.264 AAC 2.0) [Multi-Audio]").is_batch);
        assert!(!p("[动漫国字幕组] 紫罗兰永恒花园 [13][End][1080P]").is_batch);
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

    /// 2026-12 用 125 部番、15980 个真实标题复核时改掉的误判
    #[test]
    fn reviewed_misparses() {
        let ep = |t: &str| p(t).episode;
        // 季数、卷数、数量不是集号
        for t in [
            "[7³ACG] SPY x FAMILY スパイファミリー Season 3 [BDRip 1080p x265 OPUS]",
            "[JAMAL] けいおん!! (K-ON!!) Season 02 [Multi-Subs]  [h264 Hi10 - FLAC+AAC+MP3]",
            "[ReinForce] 葬送的芙莉莲/Sousou no Frieren Vol 4 (BDRip 1920x1080 x264 FLAC)",
            "[LowPower-Raws] 進撃の巨人 The Final Season Part 1 (BD 1080P x264 FLAC)",
            "Keroro Gunsou Movie 1 (2006) 1080p U-NEXT WEB-DL AAC2.0 H.264 [Sergeant Frog Movie]",
            "[Nemuri] CLANNAD クラナド (2003-2009) Discography / Collection [30 CDs] [FLAC]",
            "Bakemonogatari (化物語 ) [3 x DVD9 PAL - FR & JAP VOSTFR 2.0]",
        ] {
            assert_eq!(ep(t), None, "{t}");
        }
        assert_eq!(ep("[shincaps] SPY×FAMILY Season 3 - 13 (BS-TX 1440x1080 MPEG2 AAC).ts"), Some(13));
        assert_eq!(
            ep("[晚街与灯][Re：从零开始的异世界生活 第四季][03 - 总集篇][WEB-DL Remux][1080P_AVC_AAC]"),
            Some(3)
        );
        // 番名里的「1-2」不是合集
        let r = p("[ToonsHub] 乱马1/2 第三季 / Ranma 1-2 (2024) Season 3 - 05 [NF][1080P][DUAL][CHS&CHT&JP&EN&KO][MKV]");
        assert_eq!((r.episode, r.is_batch, r.batch_range), (Some(5), false, None));
        assert_eq!(r.title.as_deref(), Some("乱马1/2 第三季 / Ranma 1-2 Season 3"));
        // 卷、剧场版、分段的编号不是集数范围
        for t in [
            "[Spartanoah] Steins;Gate S1 - Vol 1-9 [BDMV 1080p AVC PCM]",
            "[VCB-Studio] 进击的巨人 / Shingeki no Kyojin 10-bit 1080p HEVC BDRip [MOVIE 1-3 Reseed + MOVIE 4-5 + LIVE Fin]",
            "[Judas] Clannad (Seasons 1-2 + OVAs) [BD 1080p][HEVC x265 10bit][Dual-Audio][Eng-Subs] (Batch)",
        ] {
            let r = p(t);
            assert_eq!((r.is_batch, r.batch_range, r.episode), (true, None, None), "{t}");
        }
        // 补上的写法
        assert_eq!(ep("【极影字幕组&SOSG字幕团】7月新番  化物语 第02v2话 GB RMVB 848x480"), Some(2));
        assert_eq!(ep("六四位元字幕組★金牌得主 第二季 Medalist 2★22(完)★1920x1080★AVC AAC MP4★繁體中文"), Some(22));
        assert_eq!(ep("【萌月字幕组】[命运石之门][Steins;Gate]『18』★[720P]☆[简体][mkv]"), Some(18));
        assert_eq!(
            p("『月光恋曲字幕社&凯神字幕团』●『CLANNAD AFTER STORY』15-17『BIG5』RMVB普屏版 640*480").batch_range,
            Some((15, 17))
        );
        assert_eq!(
            p("[MagicStar] 大叔喜欢可爱小玩意 / おじさんはカワイイものがお好き。 EP03-EP05 END [WEBDL] [1080p]").batch_range,
            Some((3, 5))
        );
    }

    #[test]
    fn reviewed_titles_groups_and_tags() {
        let title = |t: &str| p(t).title;
        // 番名里的【】和括号里的季数
        for (t, expected) in [
            (
                "[LoliHouse] 【我推的孩子】 第三季 / Oshi no Ko S3 - 08 [WebRip 1080p HEVC-10bit AAC][简繁内封字幕]",
                "我推的孩子 第三季 / Oshi no Ko S3",
            ),
            (
                "[ANi] 用【循環利息】強制收回借出的魔力 - 04 [1080P][Baha][WEB-DL][AAC AVC][CHT][MP4]",
                "用 循環利息 強制收回借出的魔力",
            ),
            (
                "[黒ネズミたち] 一拳超人(第三季) / One Punch Man 3 - 34 (Baha 1920x1080 AVC AAC MP4)",
                "一拳超人 第三季 / One Punch Man 3",
            ),
            ("[萌樱字幕组][金牌得主][第二季][06][Webrip][1080p][简日内嵌]", "金牌得主 第二季"),
            (
                "[JasinChen][进击的巨人][進撃の巨人][Attack on Titan][BDRIP 1080p][HEVC h265][Hi10P FLAC](season1)",
                "进击的巨人",
            ),
            (
                "【极影字幕社】 ★7月新番 【来自深渊 烈日的黄金乡】【Made in Abyss - Retsujitsu no Ougonkyou】【12】【END】GB MP4_1080P",
                "来自深渊 烈日的黄金乡",
            ),
            // 集号紧跟番名时不吃掉番名的最后一个字（「第二季」变成「第二」会被当成第一季）
            ("【OTL字幕组】【轻音少女_第二季_08】【848×480】【RMVB】", "轻音少女 第二季"),
            ("侦探已经死了.第一季.02.中日双语.HDTV.720P.甜饼字幕组.mp4", "侦探已经死了 第一季"),
            ("来自深渊09v2 [iQIYI] (1080P/720P x264-Hi444P10 AAC 简体中文&日文字幕)", "来自深渊"),
            ("【星塔汉化组】冷淡的佐藤同学只对我撒娇01", "冷淡的佐藤同学只对我撒娇"),
            // 番名前的标签与符号
            ("[FLsnow][TVRIP][CLANNAD -AFTER STORY-][HD][14話][簡+繁中MKV][請看註解]", "CLANNAD -AFTER STORY"),
            (
                "【动漫花园★动音组】【09年7月新番】【Bakemonogatari_化物语】【04】【BIG5】【480P】【MKV】",
                "Bakemonogatari 化物语",
            ),
            ("【SOSG字幕团】＊[CLANNAD][22][形影成双][RMVB][4:3普屏]【服务器种】", "CLANNAD"),
        ] {
            assert_eq!(title(t).as_deref(), Some(expected), "{t}");
        }
        // 零宽字符
        let r = p("\u{200b}【喵萌茶会字幕組】★1月新番【紫罗兰永恒花园】[13][720P][MP4][繁体]");
        assert_eq!(
            (r.group.as_deref(), r.title.as_deref(), r.episode),
            (Some("喵萌茶会字幕組"), Some("紫罗兰永恒花园"), Some(13))
        );
        assert_eq!(
            p("[7³ACG\u{200b}] Sousou no Frieren 葬送のフリーレン S1 [BDRip 1080p AV1 OPUS]")
                .group
                .as_deref(),
            Some("7³ACG")
        );
        // 版本
        for (t, expected) in [
            ("[澄空学园] 紫罗兰永恒花园 第07话 MP4 720p v2", 2),
            ("[Seed-Raws] 進撃の巨人 Shingeki no Kyojin - 第01-03話 (BD 1280x720 AVC AAC).mp4 (v2)", 2),
            ("【Otaku的固有结界】《新世纪福音战士 碇真嗣育成计划》【高桥修】【第44话V2】", 2),
            ("【坑狼小队】★[魔法少女小圆][01-12完结][x264(10bit)_FLAC][BD_1080P][中日双语字幕][MKV]v3", 3),
            ("[100826][NitroPlus]STEINS;GATE（命运石之门） (Original Disk Ver.+V1.1完全汉化补丁)", 1),
            ("(J2) 凉宫春日的忧郁 Suzumiya Haruhi no Yuutsu 第12话V15498 576p MKV 港/日配音 外挂繁体字幕", 1),
            ("[Group] Title - 05 [WebRip 1080p AV1 AAC]", 1),
        ] {
            assert_eq!(p(t).version, expected, "{t}");
        }
        // 繁体写法的「簡」、内挂
        let r = p("[FLsnow][TVRIP][CLANNAD -AFTER STORY-][HD][22話][簡+繁中MKV][請看註解]");
        assert_eq!(r.subtitle, Some(ParsedSubtitle::Both));
        let r = p("[藪貓字幕組] 來自深淵(Made in Abyss) - 02 [720p][MKV][繁简內掛]");
        assert_eq!((r.subtitle, r.sub_format), (Some(ParsedSubtitle::Both), Some(SubFormat::Internal)));
    }

    /// `Bounded` 的快速否决不能改变 Unicode `\b` 的结果：汉字算单词字符，紧跟汉字的 EP、v2 后面的汉字都不算边界
    #[test]
    fn unicode_word_boundaries_are_kept() {
        assert_eq!(p("[Group] 某番EP05 [1080p]").episode, None);
        assert_eq!(p("[Group] 某番 EP05 [1080p]").episode, Some(5));
        assert!(!p("[Group] 某番EP01-12 [1080p]").is_batch);
        assert_eq!(p("[Group] 某番 EP01-12 [1080p]").batch_range, Some((1, 12)));
    }

    #[test]
    fn movie_ordinal_is_not_episode() {
        for t in [
            "[DBD-Raws][名侦探柯南/Detective Conan/名探侦コナン][剧场版][24][绯色的子弹/绯色の弾丸][1080P][BDRip][HEVC-10bit][FLAC][MKV]",
            "[名侦探柯南剧场版][M25][万圣节的新娘][BDRip][无字幕][1080P][MP4]",
            "[雪飘工作室][名侦探柯南][剧场版12][战栗的乐谱][1080P]",
            "[Group] 名侦探柯南 剧场版第26部 黑铁的鱼影 [1080P]",
        ] {
            assert_eq!(p(t).episode, None, "{t}");
        }
        // 明确写了「集」的仍是集号；B-Global 剧场版的「- 01」照常
        assert_eq!(
            p("[风车字幕组][名侦探柯南][剧场版第21部殷红的恋歌联动&特典][855集][消失的黑带之谜][简体][MP4][1080P]").episode,
            Some(855)
        );
        assert_eq!(
            p("[NC-Raws] 名侦探柯南 万圣节的新娘 / Detective Conan Movie 25: Halloween no Hanayome - 01 (B-Global 3840x2160 HEVC AAC MKV)").episode,
            Some(1)
        );
        assert_eq!(p("[Group] Show M 03 [1080p]").episode, Some(3));
    }

    #[test]
    fn pack_marked_needs_range_or_word() {
        assert!(pack_marked(
            "【幻樱字幕组】【剧场版】【七人魔法使 悠久图书馆和炼金术少女+天空图书馆和真红的魔王】【BDrip】【1080P】【合集】"
        ));
        assert!(pack_marked("[KMTeams] 罗小黑战记 Legend of LuoXiaohei 1-28+3sp (Bilibili 1280x1024 x264 AAC)"));
        assert!(!pack_marked(
            "【喵萌奶茶屋】★剧场版★[青春猪头/笨蛋少年不会梦到怀梦美少女][1080p][简繁日外挂][Fin]"
        ));
        assert!(!pack_marked(
            "[千夏&喵萌奶茶屋&VCB-Studio] Mahou Shoujo Lyrical Nanoha Reflection / 魔法少女奈叶 Reflection 10-bit 1080p HEVC BDRip [Fin]"
        ));
    }
}
