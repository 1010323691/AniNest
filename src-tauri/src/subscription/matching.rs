//! 番名校验：找不到对应番剧页、退化为关键字搜索时，防止把续作、剧场版、同名番的同号集数下错。

use std::collections::BTreeSet;
use std::sync::LazyLock;

use regex::Regex;

/// 区分续作/衍生作品的标记：季数、剧场版、OVA 等
static MARKERS: LazyLock<Vec<(Regex, &'static str)>> = LazyLock::new(|| {
    [
        // 分割放送的第几部分（「第2部分」「第2クール」「Part 2」「後半」「後編」）：同一季的后半段，不是新的一季。
        // 放在「第N部」前面，免得只吃掉「第3部」留下「分」；前半、前编算第 1 部分
        (r"第\s*([一二三四五六七八九十\d]+)\s*部分", "part"),
        (r"(?i)第\s*([一二三四五六七八九十\d]+)\s*(?:クール|cour)", "cour"),
        // 以下写法以前不算标记（「cour」）：只用来分季，不参与资源番名比较，免得资源与番名一边写一边没写时被丢掉
        (r"(?i)\bpart\.?\s*(\d+)", "cour"),
        (r"(?i)\b(\d+)(?:st|nd|rd|th)\s*(?:cour\b|クール)", "cour"),
        (r"(\d+)\s*クール目", "cour"),
        (r"パート\s*(\d+)", "cour"),
        (r"(前半|後半|后半)(?:クール|部分)?(?:$|[^\p{L}\p{N}])", "cour"),
        (r"(前編|前编|後編|后编)", "cour"),
        (r"第\s*([一二三四五六七八九十\d]+)\s*(?:[季期部]|シリーズ|シーズン)", "season"),
        (r"シーズン\s*(\d+)", "season"),
        (r"(?i)\bseason\s*(\d+)", "season"),
        (r"(?i)\b(\d+)(?:st|nd|rd|th)\s+season", "season"),
        (r"(?i)\b(second|third|fourth|fifth|sixth)\s+season", "season"),
        (r"(?i)\bs(\d{1,2})\b", "season"),
        (r"(?i)剧场版|劇場版|\bmovie\b|\bthe movie\b", "movie"),
        (r"(?i)\bova\b|\boad\b", "ova"),
        (r"(?i)续篇|續篇|后篇|後篇|完结篇|完結篇|\bfinal\s+season\b", "sequel"),
    ]
    .into_iter()
    .map(|(p, k)| (Regex::new(p).expect("regex"), k))
    .collect()
});

/// 季数与分段标记（分段有「第N部分」与以前不算标记的写法两类）
fn seasonal(kind: &str) -> bool {
    matches!(kind, "season" | "part" | "cour")
}

fn cn_number(s: &str) -> String {
    let digits = ["零", "一", "二", "三", "四", "五", "六", "七", "八", "九", "十"];
    let words = ["zero", "first", "second", "third", "fourth", "fifth", "sixth"];
    match s {
        "前半" | "前編" | "前篇" | "前编" => return "1".into(),
        "後半" | "后半" | "後編" | "後篇" | "后篇" | "后编" => return "2".into(),
        _ => {}
    }
    match digits
        .iter()
        .position(|d| *d == s)
        .or_else(|| words.iter().position(|w| w.eq_ignore_ascii_case(s)))
    {
        Some(n) => n.to_string(),
        None => s.trim_start_matches('0').to_owned(),
    }
}

/// 去掉分段标记：「第2部分」里的「第2部」不能再当成季数
fn without_parts(title: &str) -> String {
    let mut t = title.to_owned();
    for (re, kind) in MARKERS.iter() {
        if matches!(*kind, "part" | "cour") {
            t = re.replace_all(&t, " ").into_owned();
        }
    }
    t
}

fn markers(title: &str) -> BTreeSet<String> {
    let mut set = BTreeSet::new();
    let rest = without_parts(title);
    for (re, kind) in MARKERS.iter() {
        let text = if matches!(*kind, "part" | "cour") { title } else { rest.as_str() };
        for c in re.captures_iter(text) {
            let value = c.get(1).map(|m| cn_number(m.as_str())).unwrap_or_default();
            // 「第一季」「第1部分」与不写等价
            if seasonal(kind) && value == "1" {
                continue;
            }
            set.insert(format!("{kind}{value}"));
        }
    }
    set
}

/// 去掉续作标记后的番名主体
fn base(title: &str) -> String {
    let mut t = title.to_owned();
    for (re, _) in MARKERS.iter() {
        t = re.replace_all(&t, " ").into_owned();
    }
    normalize(&t)
}

/// 用于比较的番名：繁体转简体、去掉空白与标点、转小写。
/// 字幕组常只发繁体标题，不转换的话按简体中文名搜到的繁体资源会被当成别的番丢掉
pub fn normalize(s: &str) -> String {
    let s: String = s.chars().filter(|c| c.is_alphanumeric()).flat_map(char::to_lowercase).collect();
    if s.is_ascii() { s } else { fast2s::convert(&s) }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TitleMatch {
    /// 与某个已知番名完全一致：可以自动下载
    Exact,
    /// 包含已知番名且续作标记一致：入库，但不自动下载
    Likely,
    /// 不是这部番（或是续作/剧场版）：丢弃
    No,
}

/// 将资源解析出的番名与番剧的已知名称（中文名、原名、搜索关键字）比较。
pub fn title_matches(release_title: &str, names: &[&str]) -> TitleMatch {
    let release_norm = base(release_title);
    if release_norm.chars().count() < 2 {
        return TitleMatch::No;
    }
    // 以前不算标记的分段写法（「Part 2」「第2クール」）不参与比较
    let compared = |t: &str| markers(t).into_iter().filter(|m| !m.starts_with("cour")).collect::<BTreeSet<_>>();
    let release_markers = compared(release_title);
    let mut best = TitleMatch::No;
    for name in names.iter().map(|n| n.trim()).filter(|n| !n.is_empty()) {
        let name_norm = base(name);
        if name_norm.chars().count() < 2 || compared(name) != release_markers {
            continue;
        }
        // 资源标题常写「中文名 / 原名」，任一部分完全一致即可
        let parts_exact = release_title.split(['/', '|', '／']).any(|p| base(p) == name_norm);
        if release_norm == name_norm || parts_exact {
            return TitleMatch::Exact;
        }
        if release_norm.contains(&name_norm) || name_norm.contains(&release_norm) {
            best = TitleMatch::Likely;
        }
    }
    best
}

/// 去掉季数与分段（第几部分）标记后的番名（保留原文写法），用于搜索不写季数、按系列绝对集数发布的资源
pub fn strip_season(title: &str) -> String {
    let mut t = title.to_owned();
    for (re, kind) in MARKERS.iter() {
        if seasonal(kind) {
            t = re.replace_all(&t, " ").into_owned();
        }
    }
    t.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// 剧场版番名的另一种写法：Bangumi 番名常不写「剧场版」而资源写（「剧场版 名侦探柯南 黑铁的鱼影」），也有反过来的。
/// 写了「剧场版」「Movie」的给出去掉后的番名，没写的给出加上「剧场版」的番名；去掉后不足两个字的不给
pub fn movie_alias(name: &str) -> Option<String> {
    let movie = &MARKERS.iter().find(|(_, kind)| *kind == "movie").expect("movie marker").0;
    if movie.is_match(name) {
        let stripped = movie.replace_all(name, " ").split_whitespace().collect::<Vec<_>>().join(" ");
        (normalize(&stripped).chars().count() >= 2).then_some(stripped)
    } else {
        (normalize(name).chars().count() >= 2).then(|| format!("剧场版 {}", name.trim()))
    }
}

/// 标题里是否写了季数（「第二季」「Season 2」「S2」等，第一季不算）
pub fn season_number(title: &str) -> Option<u32> {
    let title = without_parts(title);
    MARKERS
        .iter()
        .filter(|(_, kind)| *kind == "season")
        .find_map(|(re, _)| cn_number(re.captures(&title)?.get(1)?.as_str()).parse().ok())
}

/// 标题里写着分割放送的后半段（第 2 部分及以后、「後半」「後編」）
pub fn has_later_part(title: &str) -> bool {
    markers(title).iter().any(|m| m.starts_with("part") || m.starts_with("cour")) || ["后篇", "後篇"].iter().any(|w| title.contains(w))
}

/// 标题里写了季数或「第N部分」：都说明不是系列的第一部
pub fn has_season_marker(title: &str) -> bool {
    markers(title).iter().any(|m| m.starts_with("season") || m.starts_with("part"))
}

/// 去掉季数等续作标记后番名主体一致。用于续作按系列绝对集数发布、标题不写季数的资源，
/// 是否属于本季要再按集数判断。剧场版、OVA 不算。
pub fn same_series(release_title: &str, names: &[&str]) -> bool {
    let seasonal = |m: &String| ["season", "part", "cour"].iter().any(|k| m.starts_with(k));
    if markers(release_title).iter().any(|m| !seasonal(m)) {
        return false;
    }
    let mut parts: Vec<String> = release_title.split(['/', '|', '／']).map(base).collect();
    parts.push(base(release_title));
    names.iter().any(|n| {
        let nb = base(n);
        nb.chars().count() >= 2 && markers(n).iter().all(seasonal) && parts.contains(&nb)
    })
}

/// 两部番去掉季数、剧场版等续作标记后，番名主体一个包含另一个（「鬼灭之刃 游郭篇」与「鬼灭之刃」），
/// 或共用系列名开头（「刀剑神域 序列之争」与「刀剑神域 爱丽丝篇」：共同开头至少 4 个汉字/假名或 8 个字母，且不少于较短番名的一半）。
/// 用于判断 Bangumi 上已有关联的两部番是否同一系列，而不是名字完全不同的衍生作品。
pub fn same_franchise(a: &[&str], b: &[&str]) -> bool {
    let (a_raw, b_raw) = (a, b);
    let bases = |names: &[&str]| names.iter().map(|n| base(n)).filter(|n| n.chars().count() >= 2).collect::<Vec<_>>();
    let (a, b) = (bases(a), bases(b));
    let shared_prefix = |x: &str, y: &str| {
        let prefix: String = x.chars().zip(y.chars()).take_while(|(p, q)| p == q).map(|(p, _)| p).collect();
        // 英文字母信息量小（「Fate」不足以说明是同一部），开头全是 ASCII 时要求更长
        let common = prefix.chars().count();
        common >= if prefix.is_ascii() { 8 } else { 4 } && common * 2 >= x.chars().count().min(y.chars().count())
    };
    a.iter()
        .any(|x| b.iter().any(|y| x.contains(y.as_str()) || y.contains(x.as_str()) || shared_prefix(x, y)))
        || word_prefix(a_raw, b_raw)
}

/// 原文以同一个词开头、随后都隔着空格（「石纪元 新世界」与「石纪元 科学与未来」、「Dr.STONE NEW WORLD」与「Dr.STONE SCIENCE FUTURE」）：
/// 共同的词至少 3 个汉字/假名或 5 个字母
fn word_prefix(a: &[&str], b: &[&str]) -> bool {
    a.iter().any(|x| {
        b.iter().any(|y| {
            let (x, y) = (x.trim(), y.trim());
            let Some(word) = x.split_whitespace().next().filter(|w| w.len() < x.len()) else {
                return false;
            };
            if !y.starts_with(word) || !y[word.len()..].starts_with(char::is_whitespace) {
                return false;
            }
            let n = normalize(word);
            n.chars().count() >= if n.is_ascii() { 5 } else { 3 }
        })
    })
}

/// 续作是另起名字的独立作品（「龙珠Z」之于「龙珠」、「ドラゴンボール超」之于「ドラゴンボールZ」）：
/// 两部番名开头相同，续作在相同开头之后直接接上新字样（中间没有空格或符号），新字样不是季数（2、Ⅱ 等），
/// 续作番名里也没有季数或分段标记。同名加空格再接季数或篇章名（「进击的巨人 第二季」「龙珠超 银河巡警篇」）仍是续季。
/// `child`、`parent` 按同一顺序给出原名与中文名，逐对比较，任一对成立即算独立作品。
pub fn independent_title(child: &[&str], parent: &[&str]) -> bool {
    child.iter().zip(parent).any(|(c, p)| {
        let (c, p) = (c.trim(), p.trim());
        let common: String = c.chars().zip(p.chars()).take_while(|(a, b)| a == b).map(|(a, _)| a).collect();
        let rest = &c[common.len()..];
        // 新字样必须紧贴共同开头：开头最后一个字与新字样第一个字都不能是空格、～、：、- 等分隔
        let attached = common.chars().last().is_some_and(char::is_alphanumeric) && rest.chars().next().is_some_and(char::is_alphanumeric);
        if common.chars().count() < 2 || !attached || has_season_marker(c) || has_later_part(c) || markers(c).iter().any(|m| m == "sequel") {
            return false;
        }
        // 全角字母数字（「２」「ＩＩ」）按半角看；新字样只是季数（「2」「Ⅱ」「2期」「SEASON2」）时仍是续季
        let half: String = rest.chars().map(fold_fullwidth).collect();
        if has_season_marker(&half) {
            return false;
        }
        let suffix = normalize(&half);
        let core = suffix
            .trim_start_matches("season")
            .trim_end_matches("期目")
            .trim_end_matches(['期', '季'])
            .trim_end_matches("season");
        let numeral = !core.is_empty()
            && (core
                .chars()
                .all(|ch| ch.is_ascii_digit() || ('Ⅰ'..='Ⅻ').contains(&ch) || ('ⅰ'..='ⅻ').contains(&ch))
                || ["ii", "iii", "iv", "v", "vi", "vii", "viii", "ix", "x"].contains(&core));
        !numeral
    })
}

/// 全角 ASCII（！到～）转成半角
fn fold_fullwidth(ch: char) -> char {
    match ch {
        '\u{FF01}'..='\u{FF5E}' => char::from_u32(ch as u32 - 0xFEE0).unwrap_or(ch),
        _ => ch,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn traditional_titles_match_simplified_names() {
        assert_eq!(normalize("轉生就是劍 第二季"), normalize("转生就是剑 第二季"));
        assert_eq!(title_matches("轉生就是劍 第二季", &["转生就是剑 第二季"]), TitleMatch::Exact);
        assert_eq!(normalize("Frieren"), "frieren");
    }

    const NAMES: &[&str] = &["间谍过家家", "SPY×FAMILY"];

    #[test]
    fn exact_and_bilingual_titles_match() {
        assert_eq!(title_matches("间谍过家家", NAMES), TitleMatch::Exact);
        assert_eq!(title_matches("间谍过家家 / SPY×FAMILY", NAMES), TitleMatch::Exact);
        assert_eq!(title_matches("SPY x FAMILY", &["SPY×FAMILY", "SPY x FAMILY"]), TitleMatch::Exact);
    }

    #[test]
    fn movie_alias_matches_either_spelling() {
        let names = |n: &str| vec![n.to_owned(), movie_alias(n).unwrap()];
        let check = |release: &str, name: &str| {
            let list = names(name);
            title_matches(release, &list.iter().map(String::as_str).collect::<Vec<_>>())
        };
        assert_eq!(check("剧场版 名侦探柯南 黑铁的鱼影", "名侦探柯南 黑铁的鱼影"), TitleMatch::Exact);
        assert_eq!(check("名侦探柯南 剧场版 黑铁的鱼影", "名侦探柯南 黑铁的鱼影"), TitleMatch::Exact);
        assert_eq!(
            check("刀剑神域 进击篇 无星之夜的咏叹调", "剧场版 刀剑神域 进击篇 无星之夜的咏叹调"),
            TitleMatch::Exact
        );
        assert_eq!(check("名侦探柯南 黑铁的鱼影", "名侦探柯南 黑铁的鱼影"), TitleMatch::Exact);
        // 季数等其他标记仍要一致
        assert_eq!(check("剧场版 名侦探柯南 黑铁的鱼影 第二季", "名侦探柯南 黑铁的鱼影"), TitleMatch::No);
        assert_eq!(movie_alias("剧场版"), None);
    }

    #[test]
    fn sequels_and_movies_are_rejected() {
        assert_eq!(title_matches("间谍过家家 第二季", NAMES), TitleMatch::No);
        assert_eq!(title_matches("SPY×FAMILY Season 2", NAMES), TitleMatch::No);
        assert_eq!(title_matches("剧场版 间谍过家家 代号：白", NAMES), TitleMatch::No);
        assert_eq!(title_matches("完全不同的番", NAMES), TitleMatch::No);
        // 订阅本身是第二季时，第二季资源才算匹配
        assert_eq!(title_matches("间谍过家家 第二季", &["间谍过家家 第二季"]), TitleMatch::Exact);
        assert_eq!(title_matches("间谍过家家 第2季", &["间谍过家家 第二季"]), TitleMatch::Exact);
    }

    #[test]
    fn same_series_ignores_season_markers() {
        assert!(same_series("葬送的芙莉莲", &["葬送的芙莉莲 第二季"]));
        assert!(same_series("葬送的芙莉莲 / Sousou no Frieren", &["葬送的芙莉莲 第二季"]));
        assert!(!same_series("剧场版 葬送的芙莉莲", &["葬送的芙莉莲 第二季"]));
        assert!(!same_series("葬送的芙莉莲 OVA", &["葬送的芙莉莲"]));
        assert!(!same_series("别的番", &["葬送的芙莉莲 第二季"]));
        assert_eq!(strip_season("葬送的芙莉莲 第二季"), "葬送的芙莉莲");
        assert_eq!(strip_season("Sousou no Frieren Season 2"), "Sousou no Frieren");
        assert_eq!(strip_season("葬送的芙莉莲"), "葬送的芙莉莲");
        assert_eq!(strip_season("石纪元 科学与未来 第3部分"), "石纪元 科学与未来");
        assert_eq!(season_number("某番 第二部"), Some(2));
        assert!(has_season_marker("葬送的芙莉莲 第二季"));
        assert!(!has_season_marker("葬送的芙莉莲 第一季"));
        assert!(!has_season_marker("葬送的芙莉莲"));
    }

    #[test]
    fn franchise_names_contain_each_other() {
        assert!(same_franchise(&["进击的巨人 第二季", "進撃の巨人 Season 2"], &["进击的巨人", "進撃の巨人"]));
        assert!(same_franchise(&["鬼灭之刃 游郭篇"], &["鬼灭之刃"]));
        assert!(same_franchise(
            &["", "Re:ゼロから始める異世界生活 3rd season"],
            &["Re:ゼロから始める異世界生活"]
        ));
        assert!(!same_franchise(&["Fate/stay night [Unlimited Blade Works]"], &["Fate/Zero"]));
        assert!(!same_franchise(&[""], &["某番"]));
        assert!(same_franchise(&["刀剑神域 序列之争"], &["刀剑神域 爱丽丝篇"]));
        assert!(!same_franchise(&["关于我转生变成史莱姆这档事"], &["关于我在无意间被隔壁的天使变成废柴这件事"]));
        assert!(!same_franchise(&["掉线神域"], &["刀剑神域"]));
        // 共用开头的一个词，各自另接副标题
        assert!(same_franchise(
            &["Dr.STONE NEW WORLD 第2クール", "石纪元 新世界 第2部分"],
            &["Dr.STONE SCIENCE FUTURE", "石纪元 科学与未来"]
        ));
    }

    #[test]
    fn independent_titles_vs_sequel_seasons() {
        let ind = |c: [&str; 2], p: [&str; 2]| independent_title(&c, &p);
        assert!(ind(["ドラゴンボール超", "龙珠超"], ["ドラゴンボールZ", "龙珠Z"]));
        assert!(!ind(["進撃の巨人 Season 3", "进击的巨人 第三季"], ["進撃の巨人 Season 2", "进击的巨人 第二季"]));
        assert!(!ind(["鬼滅の刃 遊郭編", "鬼灭之刃 游郭篇"], ["鬼滅の刃 無限列車編", "鬼灭之刃 无限列车篇"]));
        assert!(ind(["ドラゴンボールZ", "龙珠Z"], ["ドラゴンボール", "龙珠"]));
        assert!(ind(["ドラゴンボールDAIMA", "龙珠大魔"], ["ドラゴンボール", "龙珠"]));
        assert!(!ind(["ドラゴンボール超 銀河パトロール", "龙珠超 银河巡警篇"], ["ドラゴンボール超", "龙珠超"]));
        assert!(!ind(["進撃の巨人 Season 2", "进击的巨人 第二季"], ["進撃の巨人", "进击的巨人"]));
        assert!(!ind(
            ["ソードアート・オンライン アリシゼーション", "刀剑神域 爱丽丝篇"],
            ["ソードアート・オンラインII", "刀剑神域 第二季"]
        ));
        assert!(!ind(
            ["ソードアート・オンラインII", "刀剑神域 第二季"],
            ["ソードアート・オンライン", "刀剑神域"]
        ));
        assert!(!ind(["黒執事Ⅱ", "黑执事Ⅱ"], ["黒執事", "黑执事"]));
        assert!(!ind(["Show 2", "某番2"], ["Show", "某番"]));
        assert!(!ind(["かぐや様は告らせたい？", ""], ["かぐや様は告らせたい", ""]));
        assert!(!ind(["ストライクウィッチーズ２", "强袭魔女２"], ["ストライクウィッチーズ", "强袭魔女"]));
        assert!(!ind(["オーバーロードＩＩ", "不死者之王ＩＩ"], ["オーバーロード", "不死者之王"]));
        assert!(!ind(["Show2期", "某番2期"], ["Show", "某番"]));
        assert!(!ind(["ShowSEASON2", "某番SEASON2"], ["Show", "某番"]));
        assert!(!ind(
            ["Dr.STONE SCIENCE FUTURE 第3クール", "石纪元 科学与未来 第3部分"],
            ["Dr.STONE SCIENCE FUTURE 第2クール", "石纪元 科学与未来 第2部分"]
        ));
        assert_eq!(strip_season("石纪元 科学与未来 第3部分"), "石纪元 科学与未来");
        assert_eq!(season_number("Dr.STONE SCIENCE FUTURE 第3クール"), None, "分段不是季数");
        assert_eq!(season_number("石纪元 科学与未来 第3部分"), None);
        assert_eq!(strip_season("銀魂. 銀ノ魂篇 後半戦"), "銀魂. 銀ノ魂篇 後半戦", "「後半戦」不是分段");
        assert_eq!(strip_season("Re:ゼロ 2nd season 後半クール"), "Re:ゼロ");
        assert!(has_later_part("某番 後編") && has_later_part("某番 后篇") && !has_later_part("某番 前編"));
        assert_eq!(
            title_matches("SPY×FAMILY Part 2", &["SPY×FAMILY"]),
            TitleMatch::Exact,
            "资源多写的分段不挡住匹配"
        );
        assert!(!same_series("某番 后篇", &["某番"]), "后篇仍是续作");
        assert_eq!(season_number("JoJo 第5部"), Some(5));
    }

    #[test]
    fn partial_names_are_only_likely() {
        assert_eq!(title_matches("间谍过家家 特别篇合辑", NAMES), TitleMatch::Likely);
        assert_eq!(title_matches("间谍过家家 第一季", NAMES), TitleMatch::Exact, "第一季等同于不写季数");
    }
}
