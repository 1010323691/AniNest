//! bangumi-data：社区维护的番剧数据（<https://github.com/bangumi-data/bangumi-data>，CC BY 4.0）。
//!
//! 只作为 Bangumi 的补充，按 Bangumi 条目 ID 对应，补上 Bangumi 接口没有的信息：
//! 精确放送时刻与周期、完结时刻、简繁英别名、资源站上的番剧 ID 与搜索词。
//! 数据缺失、出错或拉取失败时一切照旧，不影响其他功能。
//!
//! 只拉取按开播年月分好的单月文件（每个约 20 KB），范围是近几季与下一季，外加已追番剧的开播月份；
//! 存入网络缓存，离线时用旧副本。资源站只取数据里的 ID 与搜索词，套用到用户自己添加的站点上，
//! 程序不使用数据里的资源站网址。

use std::collections::HashMap;
use std::sync::{Arc, Mutex as StdMutex, RwLock};
use std::time::Duration;

use chrono::{DateTime, Datelike, NaiveDate, Utc};
use serde::{Deserialize, Serialize};

use super::http::Http;
use crate::core::{AppError, AppResult};
use crate::models::anime::AnimeSummary;

/// 单月文件的来源，按顺序尝试：jsDelivr 的几个节点在国内通常更快，GitHub 原始地址兜底
const SOURCES: [&str; 4] = [
    "https://cdn.jsdelivr.net/gh/bangumi-data/bangumi-data@master/data/items/",
    "https://fastly.jsdelivr.net/gh/bangumi-data/bangumi-data@master/data/items/",
    "https://gcore.jsdelivr.net/gh/bangumi-data/bangumi-data@master/data/items/",
    "https://raw.githubusercontent.com/bangumi-data/bangumi-data/master/data/items/",
];
/// 网络缓存的 key 前缀（与来源地址无关，换节点不影响缓存）
pub const CACHE_PREFIX: &str = "bangumi-data:items/";
/// 当季与下一季的更新周期（CDN 本身也缓存半天）
const RECENT_TTL: Duration = Duration::from_secs(12 * 3600);
/// 往季数据很少再变
const PAST_TTL: Duration = Duration::from_secs(7 * 24 * 3600);
/// 下一季的文件开播前一两周才出现：没有时隔这么久再试
const MISSING_RETRY_SECS: i64 = 12 * 3600;
/// 与 Bangumi 开播日相差超过这么多天，视为对应错了条目，不用这条数据
const MAX_DATE_DRIFT_DAYS: i64 = 3;
const JST_SECS: i64 = 9 * 3600;
/// 深夜档的日期口径：日本时间 5 点前播出的算前一天（Bangumi 与字幕组的习惯写法，如「周三 25:00」）
const LATE_NIGHT_SECS: i64 = 5 * 3600;
/// 每部番最多取这么多个别名
const MAX_ALIASES: usize = 12;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Tv,
    Web,
    Movie,
    Ova,
}

/// 一部番在 bangumi-data 里的信息
#[derive(Debug, Clone, PartialEq)]
pub struct Entry {
    pub kind: Kind,
    /// 开播（首映、首发）时刻，Unix 秒
    pub begin: i64,
    /// 每周放送的周期起点（只认每周一次的周期）
    pub weekly: Option<i64>,
    /// 完结时刻：完结后才有，在播时为空，所以「没有」不代表还在播
    pub end: Option<i64>,
    /// 番剧页型资源站上的番剧 ID
    pub page_id: Option<String>,
    /// 资源站搜索词，按站点路径格式区分（见 [`SearchDialect`]）
    pub search_terms: Vec<(SearchDialect, String)>,
    /// 原名与简繁英译名
    pub aliases: Vec<String>,
    /// 繁体中文名
    pub hant: Option<String>,
    /// 在整部剧里是第几季（来自 TMDB 的季号；第一季或未知时为空）
    pub season: Option<u32>,
    /// 这一条就是 TMDB 上的整部剧（或其第一季、且从第 1 集开始）时的 TMDB 剧集 ID：
    /// 只有这种情况能让媒体服务器按 ID 准确刮削，拆季、续作并入同一季的不给
    pub tmdb_show: Option<u64>,
    /// MyAnimeList 条目 ID（用于按集查询片头片尾时间，见 [`super::aniskip`]）
    pub mal: Option<u64>,
}

/// 资源站搜索词适用的站点格式（按站点 RSS 路径区分，不涉及站点地址）
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SearchDialect {
    /// `/topics/rss/rss.xml?keyword=` 一类：支持空格（与）和 `|`（或）
    Topics,
    /// `/rss.xml?keyword=` 一类
    RssXml,
}

/// 时间表、卡片用的放送信息（随番剧条目一起返回给界面）
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Airing {
    /// 首播时刻；每周放送时为周期起点（Unix 秒）
    pub start: i64,
    /// 每周放送一次
    pub weekly: bool,
    /// 已完结的时刻
    pub end: Option<i64>,
}

#[derive(Deserialize)]
struct RawItem {
    #[serde(default, rename = "titleTranslate")]
    title_translate: HashMap<String, Vec<String>>,
    #[serde(default)]
    title: String,
    #[serde(default, rename = "type")]
    kind: String,
    #[serde(default)]
    begin: String,
    #[serde(default)]
    broadcast: String,
    #[serde(default)]
    end: String,
    #[serde(default)]
    sites: Vec<RawSite>,
}

#[derive(Deserialize)]
struct RawSite {
    site: String,
    #[serde(default)]
    id: Option<String>,
}

fn time(s: &str) -> Option<i64> {
    DateTime::parse_from_rfc3339(s.trim()).ok().map(|t| t.timestamp())
}

impl RawItem {
    /// 转成条目；没有 Bangumi ID 或开播时刻的不要
    fn entry(&self) -> Option<(i64, Entry)> {
        let id_of = |name: &str| {
            self.sites
                .iter()
                .find(|s| s.site == name)
                .and_then(|s| s.id.as_deref())
                .map(str::trim)
                .filter(|s| !s.is_empty())
        };
        let bangumi_id: i64 = id_of("bangumi")?.parse().ok().filter(|id| *id > 0)?;
        let kind = match self.kind.as_str() {
            "tv" => Kind::Tv,
            "web" => Kind::Web,
            "movie" => Kind::Movie,
            "ova" => Kind::Ova,
            _ => return None,
        };
        let begin = time(&self.begin)?;
        // 周期起点与开播时刻相差超过一天的，周期不可信（例如先发几集再转为周更、或填错）
        let weekly = match self.broadcast.split('/').collect::<Vec<_>>().as_slice() {
            ["R", start, "P7D"] => time(start).filter(|s| (s - begin).abs() <= 24 * 3600),
            _ => None,
        };
        let mut aliases: Vec<String> = Vec::new();
        let mut push = |s: &str| {
            let s = s.trim();
            if aliases.len() < MAX_ALIASES && super::bangumi::usable_alias(s) && !aliases.iter().any(|a| a == s) {
                aliases.push(s.to_owned());
            }
        };
        push(&self.title);
        for lang in ["zh-Hans", "zh-Hant", "en"] {
            for t in self.title_translate.get(lang).into_iter().flatten() {
                push(t);
            }
        }
        let hant = self
            .title_translate
            .get("zh-Hant")
            .and_then(|v| v.first())
            .map(|s| s.trim().to_owned())
            .filter(|s| !s.is_empty());
        let mut search_terms = Vec::new();
        if let Some(t) = id_of("dmhy") {
            search_terms.push((SearchDialect::Topics, t.to_owned()));
        }
        if let Some(t) = id_of("acgnx") {
            search_terms.push((SearchDialect::RssXml, t.to_owned()));
        }
        // TMDB 的 ID 形如 tv/123/season/2（可能还带 /episode/N）
        let season = id_of("tmdb").and_then(|t| {
            let parts: Vec<&str> = t.split('/').collect();
            parts
                .iter()
                .position(|p| *p == "season")
                .and_then(|i| parts.get(i + 1))
                .and_then(|s| s.parse::<u32>().ok())
        });
        let tmdb_show = id_of("tmdb").and_then(|t| {
            let parts: Vec<&str> = t.split('/').collect();
            match parts.as_slice() {
                ["tv", id] | ["tv", id, "season", "1"] => id.parse().ok(),
                _ => None,
            }
        });
        let entry = Entry {
            kind,
            begin,
            weekly,
            end: time(&self.end),
            page_id: id_of("mikan").filter(|s| s.bytes().all(|b| b.is_ascii_digit())).map(str::to_owned),
            search_terms,
            aliases,
            hant,
            season: season.filter(|s| *s > 1),
            tmdb_show,
            mal: id_of("mal").and_then(|s| s.parse().ok()).filter(|id| *id > 0),
        };
        Some((bangumi_id, entry))
    }
}

/// 解析一个单月文件
fn parse_month(body: &str) -> Vec<(i64, Entry)> {
    match serde_json::from_str::<Vec<RawItem>>(body) {
        Ok(items) => items.iter().filter_map(RawItem::entry).collect(),
        Err(e) => {
            tracing::warn!(error = %e, "bangumi-data 文件格式无法识别");
            Vec::new()
        }
    }
}

/// 日本时间的日期
fn jst_date(t: i64) -> Option<NaiveDate> {
    DateTime::<Utc>::from_timestamp(t + JST_SECS, 0).map(|d| d.date_naive())
}

/// 深夜口径下是星期几（1 = 周一 … 7 = 周日）
fn late_night_weekday(t: i64) -> Option<u8> {
    DateTime::<Utc>::from_timestamp(t + JST_SECS - LATE_NIGHT_SECS, 0).map(|d| d.weekday().number_from_monday() as u8)
}

type Index = HashMap<i64, Vec<Entry>>;

pub struct BangumiData {
    http: Arc<Http>,
    index: RwLock<Arc<Index>>,
    /// 还不存在的单月文件 → 下次再试的时刻
    missing: StdMutex<HashMap<(i32, u32), i64>>,
}

impl BangumiData {
    pub fn new(http: Arc<Http>) -> Self {
        Self {
            http,
            index: RwLock::new(Arc::new(HashMap::new())),
            missing: StdMutex::new(HashMap::new()),
        }
    }

    /// 要读取的月份：前三季到下一季（共 15 个月），再加上 `extra`（已追番剧的开播月份）
    pub fn months(today: NaiveDate, extra: &[(i32, u32)]) -> Vec<(i32, u32)> {
        let season_start = (today.month0() / 3) * 3;
        let mut first = today.year() * 12 + season_start as i32 - 9;
        let last = today.year() * 12 + season_start as i32 + 5;
        let mut out = Vec::new();
        while first <= last {
            out.push((first.div_euclid(12), first.rem_euclid(12) as u32 + 1));
            first += 1;
        }
        for m in extra {
            if !out.contains(m) {
                out.push(*m);
            }
        }
        out
    }

    fn recent(today: NaiveDate, (year, month): (i32, u32)) -> bool {
        let this_season = today.year() * 12 + ((today.month0() / 3) * 3) as i32;
        year * 12 + month as i32 > this_season
    }

    /// 只读本地缓存建立索引（启动时，不联网）
    pub async fn load_cached(&self, extra: &[(i32, u32)]) {
        let today = Utc::now().date_naive();
        let mut bodies = Vec::new();
        for m in Self::months(today, extra) {
            let none = || async { Err(AppError::Network("无缓存".into())) };
            if let Ok((body, _)) = self.http.cached_entry(&Self::key(m), Duration::ZERO, true, none).await {
                bodies.push(body);
            }
        }
        self.rebuild(&bodies);
    }

    /// 按更新周期刷新并重建索引；单个文件失败时沿用旧缓存，都失败时索引不变。
    /// 某个文件因网络原因取不到时，本轮其余月份只读缓存，下一轮再试，不让数据源不可达拖住整轮预加载
    pub async fn refresh(&self, extra: &[(i32, u32)]) {
        let today = Utc::now().date_naive();
        let now = Utc::now().timestamp();
        let mut bodies = Vec::new();
        let mut offline = false;
        for m in Self::months(today, extra) {
            if self.missing.lock().unwrap_or_else(|e| e.into_inner()).get(&m).is_some_and(|retry| *retry > now) {
                continue;
            }
            let ttl = if Self::recent(today, m) { RECENT_TTL } else { PAST_TTL };
            let result = if offline {
                let none = || async { Err(AppError::Network("本轮不再请求".into())) };
                self.http.cached_entry(&Self::key(m), ttl, true, none).await
            } else {
                self.http.cached_entry(&Self::key(m), ttl, false, || self.fetch(m)).await
            };
            match result {
                Ok((body, _)) => bodies.push(body),
                Err(AppError::NotFound) => {
                    self.missing.lock().unwrap_or_else(|e| e.into_inner()).insert(m, now + MISSING_RETRY_SECS);
                }
                Err(_) if offline => {}
                Err(e) => {
                    tracing::warn!(year = m.0, month = m.1, error = %e, "获取 bangumi-data 失败，本轮其余月份只用缓存");
                    offline = true;
                }
            }
        }
        if !bodies.is_empty() {
            self.rebuild(&bodies);
        }
    }

    fn key((year, month): (i32, u32)) -> String {
        format!("{CACHE_PREFIX}{year}/{month:02}.json")
    }

    async fn fetch(&self, (year, month): (i32, u32)) -> AppResult<String> {
        let mut last = AppError::Network("无法获取 bangumi-data".into());
        for base in SOURCES {
            match self.http.get_text(&format!("{base}{year}/{month:02}.json")).await {
                Ok(body) => return Ok(body),
                Err(e) => last = e,
            }
        }
        Err(last)
    }

    fn rebuild(&self, bodies: &[String]) {
        let mut index: Index = HashMap::new();
        for body in bodies {
            for (id, entry) in parse_month(body) {
                let list = index.entry(id).or_default();
                if !list.contains(&entry) {
                    list.push(entry);
                }
            }
        }
        *self.index.write().unwrap_or_else(|e| e.into_inner()) = Arc::new(index);
    }

    #[cfg(test)]
    pub fn set_index_from(&self, bodies: &[String]) {
        self.rebuild(bodies);
    }

    /// 某个 Bangumi 条目对应的数据。同一条目有多条记录（例如分两季放送）时取已开播的最新一条；
    /// 与 Bangumi 开播日对不上的不用
    pub fn entry(&self, id: i64, air_date: Option<&str>, now: i64) -> Option<Entry> {
        let index = self.index.read().unwrap_or_else(|e| e.into_inner()).clone();
        let list = index.get(&id)?;
        let started = list.iter().filter(|e| e.begin <= now).max_by_key(|e| e.begin);
        let entry = started.or_else(|| list.iter().min_by_key(|e| e.begin))?;
        if let Some(date) = air_date.and_then(|d| NaiveDate::parse_from_str(d, "%Y-%m-%d").ok()) {
            let drift = (jst_date(entry.begin)? - date).num_days().abs();
            if drift > MAX_DATE_DRIFT_DAYS {
                return None;
            }
        }
        Some(entry.clone())
    }

    /// Bangumi 条目对应的 MAL ID。索引里没有（较早的番不在常规读取范围内）时，
    /// 按 Bangumi 开播日读取那个月（及相差不超过 3 天的相邻月）的文件，长期缓存
    pub async fn mal_id(&self, id: i64, air_date: Option<&str>) -> Option<u64> {
        let now = Utc::now().timestamp();
        if let Some(e) = self.entry(id, air_date, now) {
            return e.mal;
        }
        let date = NaiveDate::parse_from_str(air_date?, "%Y-%m-%d").ok()?;
        let mut months = Vec::new();
        for d in [
            date,
            date - chrono::Days::new(MAX_DATE_DRIFT_DAYS as u64),
            date + chrono::Days::new(MAX_DATE_DRIFT_DAYS as u64),
        ] {
            let m = (d.year(), d.month());
            if !months.contains(&m) {
                months.push(m);
            }
        }
        let mut found: Vec<Entry> = Vec::new();
        for m in months {
            let Ok((body, _)) = self.http.cached_entry(&Self::key(m), PAST_TTL, false, || self.fetch(m)).await else {
                continue;
            };
            found.extend(parse_month(&body).into_iter().filter(|(bid, _)| *bid == id).map(|(_, e)| e));
        }
        found
            .into_iter()
            .filter(|e| jst_date(e.begin).is_some_and(|b| (b - date).num_days().abs() <= MAX_DATE_DRIFT_DAYS))
            .filter(|e| e.begin <= now)
            .max_by_key(|e| e.begin)
            .and_then(|e| e.mal)
    }

    /// 给列表里的番剧补上放送信息
    pub fn annotate(&self, items: &mut [AnimeSummary]) {
        let now = Utc::now().timestamp();
        for a in items {
            a.airing = self.airing(a, now);
        }
    }

    fn airing(&self, a: &AnimeSummary, now: i64) -> Option<Airing> {
        let e = self.entry(a.id, a.air_date.as_deref(), now)?;
        // 星期与 Bangumi 对不上时不用周期（两边至少有一边错了，界面按 Bangumi 显示）
        let weekly = e.weekly.filter(|w| a.air_weekday.is_none_or(|d| late_night_weekday(*w) == Some(d)));
        Some(Airing {
            start: weekly.unwrap_or(e.begin),
            weekly: weekly.is_some(),
            end: e.end,
        })
    }
}
#[cfg(test)]
mod tests {
    use super::*;

    pub(crate) const SAMPLE: &str = r#"[
      {"title":"転生したら剣でした II","titleTranslate":{"zh-Hans":["转生成为魔剑 第二季","转生就是剑 第二季"],"zh-Hant":["轉生就是劍 第二季"],"en":["Reincarnated as a Sword Season 2"]},
       "type":"tv","lang":"ja","officialSite":"","begin":"2026-10-07T15:00:00.000Z","broadcast":"R/2026-10-07T15:00:00.000Z/P7D","end":"","comment":"",
       "sites":[{"site":"bangumi","id":"412008"},{"site":"mikan","id":"4056"},{"site":"dmhy","id":"轉生 劍|魔劍"},{"site":"tmdb","id":"tv/134667/season/2"},{"site":"mal","id":"54112"}]},
      {"title":"紫禁・御猫房","titleTranslate":{},"type":"web","begin":"2026-10-10T04:00:00.000Z","broadcast":"R/2026-10-14T04:00:00.000Z/P7D","end":"",
       "sites":[{"site":"bangumi","id":"434816"}]},
      {"title":"剧场版","titleTranslate":{},"type":"movie","begin":"2026-10-10T00:00:00.000Z","broadcast":"R/2026-10-10T00:00:00.000Z/P0D","end":"",
       "sites":[{"site":"mikan","id":"1"}]},
      {"title":"完結済み","titleTranslate":{},"type":"tv","begin":"2026-07-02T15:00:00.000Z","broadcast":"R/2026-07-02T15:00:00.000Z/P7D","end":"2026-09-17T15:30:00.000Z",
       "sites":[{"site":"bangumi","id":"500"}]}
    ]"#;

    fn data() -> BangumiData {
        let db = sqlx::SqlitePool::connect_lazy("sqlite::memory:").unwrap();
        let d = BangumiData::new(Arc::new(Http::new(&Default::default(), db).unwrap()));
        d.set_index_from(&[SAMPLE.to_owned()]);
        d
    }

    fn at(s: &str) -> i64 {
        time(s).unwrap()
    }

    #[tokio::test]
    async fn parses_entries_and_checks_them_against_bangumi() {
        let d = data();
        let now = at("2026-10-20T00:00:00Z");
        let e = d.entry(412008, Some("2026-10-07"), now).expect("entry");
        assert_eq!(e.kind, Kind::Tv);
        assert_eq!(e.weekly, Some(at("2026-10-07T15:00:00Z")));
        assert_eq!(e.page_id.as_deref(), Some("4056"));
        assert_eq!(e.mal, Some(54112));
        assert_eq!(d.entry(434816, None, now).expect("web").mal, None);
        assert_eq!(e.search_terms, vec![(SearchDialect::Topics, "轉生 劍|魔劍".to_owned())]);
        assert_eq!(e.hant.as_deref(), Some("轉生就是劍 第二季"));
        assert_eq!(e.season, Some(2));
        assert_eq!(e.tmdb_show, None, "第二季不给整剧 ID");
        assert!(e.aliases.contains(&"Reincarnated as a Sword Season 2".to_owned()));
        // 开播日与 Bangumi 相差太多：认为对应错了
        assert!(d.entry(412008, Some("2026-07-07"), now).is_none());
        // 周期起点比开播晚好几天：周期不可信，其余照用
        assert_eq!(d.entry(434816, None, now).expect("entry").weekly, None);
        // 没有 Bangumi ID 的不收
        assert_eq!(d.index.read().unwrap().len(), 3);
    }

    #[tokio::test]
    async fn airing_uses_late_night_weekday() {
        let d = data();
        let mut a = AnimeSummary {
            id: 412008,
            name: String::new(),
            name_cn: String::new(),
            cover: None,
            air_date: Some("2026-10-07".into()),
            air_weekday: Some(3),
            score: None,
            rank: None,
            eps: Some(12),
            platform: None,
            popularity: 0,
            airing: None,
        };
        // 日本时间周四 0:00 播出，按深夜口径是周三
        let airing = d.airing(&a, at("2026-10-20T00:00:00Z")).expect("airing");
        assert!(airing.weekly);
        assert_eq!(airing.start, at("2026-10-07T15:00:00Z"));
        // 与 Bangumi 的星期对不上：不用周期
        a.air_weekday = Some(5);
        assert!(!d.airing(&a, at("2026-10-20T00:00:00Z")).expect("airing").weekly);
        let ended = d.entry(500, Some("2026-07-02"), at("2026-10-20T00:00:00Z")).expect("entry");
        assert_eq!(ended.end, Some(at("2026-09-17T15:30:00Z")));
    }

    /// 联网实测：从真实来源取数并建立索引（`cargo test -- --ignored live_fetch`）
    #[tokio::test]
    #[ignore = "需要联网"]
    async fn live_fetch() {
        let (_tmp, http) = crate::providers::live_tests::http().await;
        let d = BangumiData::new(http);
        d.refresh(&[]).await;
        let size = d.index.read().unwrap().len();
        assert!(size > 200, "索引条目 {size}");
        let e = d.entry(412008, Some("2026-10-07"), Utc::now().timestamp()).expect("转生就是剑 第二季");
        assert!(e.weekly.is_some());
        // 再取一次全部命中缓存
        d.load_cached(&[]).await;
        assert_eq!(d.index.read().unwrap().len(), size);
    }

    #[test]
    fn months_cover_recent_seasons_and_next() {
        let today = NaiveDate::from_ymd_opt(2026, 12, 4).unwrap();
        let m = BangumiData::months(today, &[(2024, 4)]);
        assert_eq!(m.first(), Some(&(2026, 1)));
        assert_eq!(m[14], (2027, 3));
        assert_eq!(m.len(), 16);
        assert!(BangumiData::recent(today, (2026, 10)));
        assert!(!BangumiData::recent(today, (2026, 9)));
    }
}
