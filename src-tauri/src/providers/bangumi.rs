//! Bangumi 番组计划 API 客户端（https://bangumi.github.io/api/）。
//! 只使用公开、无需登录的只读接口；带本地缓存与请求间隔限制。

use std::borrow::Cow;
use std::collections::{HashMap, HashSet};
use std::future::Future;
use std::pin::Pin;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, LazyLock, Mutex as StdMutex};
use std::task::Poll;
use std::time::{Duration, Instant};

use chrono::{Datelike, NaiveDate, Utc};
use quick_xml::escape::{resolve_xml_entity, unescape_with};
use regex::Regex;
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::json;
use tokio::sync::Mutex;

use super::http::{FailKind, Failure, Http, Issue, IssueKind};
use crate::config::MirrorHosts;
use crate::core::{AppError, AppResult};
use crate::models::anime::{AnimeDetail, AnimeSummary, CalendarDay, Episode, Page};

const API: &str = "https://api.bgm.tv";
/// 连通检测用的接口（经 [`health_url`] 使用）：单个条目，官方正常时 1 秒内返回。
/// 放送日历要汇总整周数据，官方高峰时需要十几秒，不能用来判断能否连上
const HEALTH_PATH: &str = "/v0/subjects/1";
/// 新版站点接口（p1）：v0 搜索接口出故障时改用它的搜索
const NEXT_API: &str = "https://next.bgm.tv";
/// 官方图片域名：缓存与数据库里统一存这个，显示时再按需换成备用源
const IMAGE_HOST: &str = "https://lain.bgm.tv";
/// 官方接口连不上后，这段时间内先走备用源，不再每次等官方超时
const OFFICIAL_RETRY_AFTER: Duration = Duration::from_secs(30 * 60);
const MIN_INTERVAL: Duration = Duration::from_millis(300);
const SUBJECT_TYPE_ANIME: i64 = 2;
/// 动画分类：TV 与 WEB（Bangumi 的 cat 参数）
const CAT_TV: u8 = 1;
pub const CAT_WEB: u8 = 5;
/// 放送日历的更新周期（一次请求、内容小，跟得紧一些）
pub const LIST_TTL: Duration = Duration::from_secs(6 * 3600);
/// 当季、未来季度番剧列表的更新周期：一季要 4 次左右的慢请求，新条目一天内补上即可
const SEASON_TTL: Duration = Duration::from_secs(12 * 3600);
/// 当季 WEB 短片列表（只给放送表标类型）的更新周期
const WEB_LIST_TTL: Duration = Duration::from_secs(24 * 3600);
/// 已结束季度的番剧列表很少变化，一周更新一次
const PAST_SEASON_TTL: Duration = Duration::from_secs(7 * 24 * 3600);
/// 条目资料的更新周期
const SUBJECT_TTL: Duration = Duration::from_secs(24 * 3600);
/// 章节列表的更新周期
const EPISODES_TTL: Duration = Duration::from_secs(6 * 3600);
/// 同一个接口刚更新失败（官方与备用源都试过）：手里有旧缓存时，这段时间内直接用旧缓存，不再重复等超时
const REFRESH_RETRY_AFTER: Duration = Duration::from_secs(2 * 60);
/// 备用源一次请求失败花的时间超过这个值（超时，而不是连接被瞬间断开）就不再重试
const MIRROR_RETRY_WITHIN: Duration = Duration::from_secs(5);
/// 本地没有缓存、又要先显示页面时，最多为一项资料等这么久
const FIRST_PAINT_WAIT: Duration = Duration::from_secs(4);

/// 连通检测的请求地址。接口前面有 CDN：固定地址会一直命中边缘缓存，源站挂了也显示正常，
/// 所以带上每次不同的参数，让请求真正到达源站
pub fn health_url(host: &str) -> String {
    format!("{host}{HEALTH_PATH}?_={}", Utc::now().timestamp_millis())
}

/// 缓存优先返回的列表：`stale` 表示已超过更新周期，界面可以先显示再请求最新
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Cached<T> {
    pub data: T,
    /// 抓取时间（Unix 秒）
    pub fetched_at: i64,
    pub stale: bool,
}

impl<T> Cached<T> {
    fn new(data: T, fetched_at: i64, ttl: Duration) -> Self {
        let stale = expired(fetched_at, ttl);
        Self { data, fetched_at, stale }
    }
}

fn expired(fetched_at: i64, ttl: Duration) -> bool {
    Utc::now().timestamp() - fetched_at >= ttl.as_secs() as i64
}

/// 今天所在的季度（年，1 冬 4 春 7 夏 10 秋 对应 1..=4），按本地时间
pub fn current_season() -> (u16, u8) {
    let today = chrono::Local::now().date_naive();
    (today.year() as u16, ((today.month() - 1) / 3 + 1) as u8)
}

/// 当前季度之前的 `n` 个季度，由近到远
pub fn previous_seasons(n: usize) -> Vec<(u16, u8)> {
    let (mut year, mut season) = current_season();
    (0..n)
        .map(|_| {
            if season == 1 {
                year -= 1;
                season = 4;
            } else {
                season -= 1;
            }
            (year, season)
        })
        .collect()
}

/// 放送表只收当季开播的番：半年番、年番跨季后要从前几个季度的列表里补回来。
/// 往前看三季，覆盖一年以内的长篇；更长的老番（柯南、航海王等）放送表本身就有。
pub const CARRYOVER_SEASONS: usize = 3;
/// 推算完结日的宽限：停播周、延期不至于让还在播的番提前消失
const CARRYOVER_GRACE_DAYS: i64 = 21;

/// 按开播日与总集数（每周一集）推算今天是否还在播；集数未知的不推算。
/// 已知完结时刻（bangumi-data）的以它为准：完结前的日子照常推算，完结后立即不再算在播
fn still_airing(anime: &AnimeSummary, today: NaiveDate) -> bool {
    let ended = anime.airing.as_ref().and_then(|a| a.end).and_then(|e| chrono::DateTime::from_timestamp(e, 0));
    if ended.is_some_and(|e| e.date_naive() < today) {
        return false;
    }
    let (Some(date), Some(eps)) = (anime.air_date.as_deref(), anime.eps) else {
        return false;
    };
    let Ok(start) = NaiveDate::parse_from_str(date, "%Y-%m-%d") else {
        return false;
    };
    let last = start + chrono::Duration::weeks(eps - 1) + chrono::Duration::days(CARRYOVER_GRACE_DAYS);
    start <= today && today <= last
}

/// 把往季开播、推算仍在播的番并入放送表对应的星期，已在表中的不重复
fn merge_carryover(days: &mut Vec<CalendarDay>, earlier: impl IntoIterator<Item = AnimeSummary>, today: NaiveDate) {
    let mut seen: HashSet<i64> = days.iter().flat_map(|d| d.items.iter().map(|a| a.id)).collect();
    for anime in earlier {
        let Some(weekday) = anime.air_weekday else { continue };
        if !still_airing(&anime, today) || !seen.insert(anime.id) {
            continue;
        }
        match days.iter_mut().find(|d| d.weekday == weekday) {
            Some(day) => day.items.push(anime),
            None => days.push(CalendarDay { weekday, items: vec![anime] }),
        }
    }
    days.sort_by_key(|d| d.weekday);
    for day in days.iter_mut() {
        day.items.sort_by_key(|a| std::cmp::Reverse(a.popularity));
    }
}

/// 单部番的资料怎么读
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Read {
    /// 只读本地缓存（不论新旧），没有时返回 [`AppError::NotFound`]
    Local,
    /// 超过更新周期就请求，失败退回旧缓存
    Refresh,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum FetchSource {
    Official,
    Mirror,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum FetchPart {
    /// 条目资料
    Subject,
    /// 正片章节
    Episodes,
}

/// 一部番的资料访问到哪一步了，给详情页说明状态用
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FetchStatus {
    pub part: FetchPart,
    /// 正在访问的来源；为空表示已经结束（失败）
    pub active: Option<FetchSource>,
    /// 这一次访问里官方、备用源各自失败的原因；没试过或还没有结果时为空
    pub official: Option<Issue>,
    pub mirror: Option<Issue>,
}

/// 失败原因保留多久：要长于 [`REFRESH_RETRY_AFTER`]，期间页面直接用旧缓存，仍能说明上次为什么失败
const FETCH_RECORD_KEEP: Duration = Duration::from_secs(10 * 60);

struct FetchRecord {
    id: u64,
    active: Option<FetchSource>,
    official: Option<Issue>,
    mirror: Option<Issue>,
    updated: Instant,
}

/// 记录一个接口的访问过程；请求被取消（离开页面）时撤下记录，成功后不留记录
struct FetchTrack<'a> {
    map: &'a StdMutex<HashMap<String, FetchRecord>>,
    path: &'a str,
    id: u64,
}

impl FetchTrack<'_> {
    fn update(&self, change: impl FnOnce(&mut FetchRecord)) {
        let mut map = self.map.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(record) = map.get_mut(self.path).filter(|r| r.id == self.id) {
            change(record);
            record.updated = Instant::now();
        }
    }

    fn begin(&self, source: FetchSource) {
        self.update(|r| r.active = Some(source));
    }

    fn failed(&self, source: FetchSource, issue: Issue) {
        self.update(|r| match source {
            FetchSource::Official => r.official = Some(issue),
            FetchSource::Mirror => r.mirror = Some(issue),
        });
    }

    fn keep_failure(&self) {
        self.update(|r| r.active = None);
    }
}

impl Drop for FetchTrack<'_> {
    fn drop(&mut self) {
        let mut map = self.map.lock().unwrap_or_else(|e| e.into_inner());
        if map.get(self.path).is_some_and(|r| r.id == self.id && r.active.is_some()) {
            map.remove(self.path);
        }
    }
}

/// 播放目录要用的 Bangumi 资料；没取到的部分为空
pub struct CatalogParts {
    pub summary: Option<AnimeSummary>,
    pub mains: Option<Vec<Episode>>,
    pub specials: Vec<Episode>,
    /// 各部分里最旧的抓取时间（Unix 秒）；什么都没有时为 0
    pub fetched_at: i64,
    /// 有缺失或超过更新周期的部分
    pub stale: bool,
}

async fn within<T>(limit: Duration, work: impl Future<Output = AppResult<T>>) -> Option<T> {
    tokio::time::timeout(limit, work).await.ok()?.ok()
}

/// 列表怎么取
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Fetch {
    /// 有缓存就直接用（不论新旧），没有才请求
    Cached,
    /// 缓存超过更新周期才请求
    Refresh,
    /// 用户手动更新：缓存超过 [`FORCE_MIN_AGE`] 就请求
    Force,
}

impl Fetch {
    fn ttl(self, normal: Duration) -> Duration {
        if self == Fetch::Force { FORCE_MIN_AGE.min(normal) } else { normal }
    }
}

/// 手动更新的最短间隔：刚更新过就不再请求，连续点击也不会增加访问量
const FORCE_MIN_AGE: Duration = Duration::from_secs(5 * 60);

/// 放送表条目缺类型、集数时用列表里同一条目的补上
fn fill_from_lists(days: &mut [CalendarDay], known: &HashMap<i64, AnimeSummary>) {
    for item in days.iter_mut().flat_map(|d| d.items.iter_mut()) {
        if let Some(k) = known.get(&item.id) {
            item.platform = item.platform.take().or_else(|| k.platform.clone());
            item.eps = item.eps.or(k.eps);
        }
    }
}

/// 季度列表怎么取：联网，或只读本地缓存
#[derive(Clone, Copy)]
enum Load {
    Network(Fetch),
    CacheOnly,
}

/// 列表获取进度（按请求页数），供界面在首次获取等较慢的场景显示
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ListProgress {
    /// 已取得的页数
    pub done: u32,
    /// 预计总页数：每月第一页返回后才知道该月有几页，之前按一页估计
    pub total: u32,
    /// 已取得的番剧数
    pub items: u32,
    /// 季度列表已取到的部分（按热度排好）：界面取到一页就先显示，不用等全部取完；放送日历没有
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub preview: Vec<AnimeSummary>,
}

/// 进度表的键：界面按同样的规则查询
pub fn season_progress_key(year: u16, season: u8) -> String {
    format!("season:{year}-{season}")
}
pub const CALENDAR_PROGRESS_KEY: &str = "calendar";

/// 一次获取结束（含出错提前返回）时撤下自己的进度；同一列表被并发获取时不误删别人的
struct ProgressGuard<'a> {
    map: &'a StdMutex<HashMap<String, (u64, ListProgress)>>,
    key: String,
    id: u64,
}

impl ProgressGuard<'_> {
    fn set(&self, progress: ListProgress) {
        self.map.lock().unwrap_or_else(|e| e.into_inner()).insert(self.key.clone(), (self.id, progress));
    }
}

impl Drop for ProgressGuard<'_> {
    fn drop(&mut self) {
        let mut map = self.map.lock().unwrap_or_else(|e| e.into_inner());
        if map.get(&self.key).is_some_and(|(id, _)| *id == self.id) {
            map.remove(&self.key);
        }
    }
}

fn season_ttl(year: u16, season: u8) -> Duration {
    if (year, season) < current_season() { PAST_SEASON_TTL } else { SEASON_TTL }
}

pub struct Bangumi {
    http: Arc<Http>,
    /// 补充数据（放送时刻、完结、别名等）
    pub data: super::bangumi_data::BangumiData,
    last_request: Mutex<Option<Instant>>,
    progress: StdMutex<HashMap<String, (u64, ListProgress)>>,
    next_progress_id: AtomicU64,
    /// 官方接口最近一次连不上的时刻；有备用源时据此决定先试哪边
    official_down_at: StdMutex<Option<Instant>>,
    /// 官方接口地址；测试里换成本机地址
    official_api: String,
    /// 新版站点接口地址（p1 搜索）；测试里换成本机地址
    official_next: String,
    /// 各搜索来源最近一次失败或被反超的时刻：之后一段时间排到后面
    search_down_at: StdMutex<HashMap<SearchSource, Instant>>,
    /// 搜索的分段超时；测试里调短
    search_timing: SearchTiming,
    /// 最近更新失败的接口路径：失败时刻与当时的网络设置版本
    refresh_failed: StdMutex<HashMap<String, (Instant, u64)>>,
    /// 各接口正在访问或最近失败的情况，键为接口路径
    fetches: StdMutex<HashMap<String, FetchRecord>>,
}

/// 没有备用源时官方接口连不上：界面据错误键弹窗提示科学上网或切换备用源
fn official_unreachable_error() -> AppError {
    AppError::Localized {
        code: "network",
        key: "bangumiUnreachable",
        message: "无法访问 Bangumi 官方数据源，请科学上网，或在设置中切换备用数据源".into(),
    }
}

/// v0 与 p1 搜索都失败（官方本身连得上）：界面明确提示是 Bangumi 官方搜索接口异常
fn search_down_error() -> AppError {
    AppError::Localized {
        code: "network",
        key: "bangumiSearchDown",
        message: "Bangumi 官方搜索接口异常，暂时搜不到番剧，请稍后再试".into(),
    }
}

/// 接口偶尔以 200 返回报错网页（如官方数据库连不上时的「Chobits Said」页），当作服务端暂时出错，不写进缓存
fn ensure_json(text: String) -> AppResult<String> {
    match serde_json::from_str::<serde::de::IgnoredAny>(&text) {
        Ok(_) => Ok(text),
        Err(_) => Err(AppError::Network("服务器暂时不可用（返回内容不是有效数据）".into())),
    }
}

fn bad_content(kind: FailKind, error: AppError) -> Failure {
    Failure {
        kind,
        issue: IssueKind::BadContent.into(),
        error,
    }
}

/// 备用源返回的内容把图片地址改成了自己的域名，换回官方域名后再缓存，切换数据源不影响已有数据
fn canonical_body(body: String, image_host: Option<&str>) -> String {
    // 不看协议：返回内容里的图片地址可能是 http 也可能是 https，之后统一升级为 https
    let bare = |h: &str| h.split_once("://").map_or(h, |x| x.1).to_owned();
    match image_host.map(bare) {
        Some(host) if host != bare(IMAGE_HOST) => body.replace(&format!("//{host}/"), &format!("//{}/", bare(IMAGE_HOST))),
        _ => body,
    }
}

/// p1 搜索结果的一项：字段名与 v0 不同，放送日期与话数只在 `info`（「12话 / 2009年10月2日 / …」）里
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct P1Subject {
    id: i64,
    #[serde(default)]
    name: String,
    #[serde(default, rename = "nameCN")]
    name_cn: String,
    #[serde(default)]
    info: String,
    images: Option<serde_json::Value>,
    rating: Option<serde_json::Value>,
    platform: Option<P1Platform>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct P1Platform {
    #[serde(default, rename = "typeCN")]
    type_cn: String,
}

#[derive(Deserialize)]
struct P1Page {
    data: Vec<P1Subject>,
    total: i64,
}

/// 把 p1 搜索结果换成 v0 搜索结果的格式（平台用中文名，与 v0 一致，如「TV」「WEB」「剧场版」）
fn p1_search_to_v0(text: &str, offset: i64) -> AppResult<String> {
    static DATE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^(\d{4})年(\d{1,2})月(\d{1,2})日$").unwrap());
    static EPS: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^(\d+)话$").unwrap());
    let page: P1Page = serde_json::from_str(text)?;
    let data: Vec<_> = page
        .data
        .into_iter()
        .map(|s| {
            let parts = s.info.split(" / ").map(str::trim);
            let date = parts.clone().find_map(|p| {
                let c = DATE.captures(p)?;
                let n = |i: usize| c[i].parse::<u32>().ok();
                NaiveDate::from_ymd_opt(n(1)? as i32, n(2)?, n(3)?).map(|d| d.format("%Y-%m-%d").to_string())
            });
            let eps = parts.clone().find_map(|p| EPS.captures(p)?[1].parse::<i64>().ok());
            json!({
                "id": s.id,
                "name": s.name,
                "name_cn": s.name_cn,
                "images": s.images,
                "rating": s.rating,
                "platform": s.platform.map(|p| p.type_cn).filter(|p| !p.is_empty()),
                "date": date,
                "eps": eps,
            })
        })
        .collect();
    Ok(json!({ "data": data, "total": page.total, "offset": offset }).to_string())
}

#[derive(Deserialize, Default)]
struct RawImages {
    large: Option<String>,
    common: Option<String>,
}

#[derive(Deserialize, Default)]
struct RawRating {
    score: Option<f64>,
    rank: Option<i64>,
}

#[derive(Deserialize, Default)]
struct RawCollection {
    doing: Option<i64>,
    wish: Option<i64>,
}

#[derive(Deserialize)]
struct RawTag {
    name: String,
    /// 打这个标签的人数；缺省（旧缓存、测试数据）视为可信
    #[serde(default)]
    count: Option<u32>,
}

/// 搜索每页条数；隐藏 WEB 时一次最多取几页
const SEARCH_PAGE: i64 = 30;
const SEARCH_MAX_PAGES: usize = 3;
/// 搜索的来源。官方 v0 优先，其次备用源 v0（设置了才有），最后官方 p1（新站接口，v0 故障时顶上）
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum SearchSource {
    OfficialV0,
    MirrorV0,
    OfficialP1,
}

/// 搜索的分段超时。实测（2026-12，NAS 直连）：官方接口 0.1–0.4 秒，p1 约 0.35 秒，bgm.lat 0.5–2.2 秒；
/// 故障时官方 v0 挂到 30 秒读超时，被墙时连接要等 10 秒超时
#[derive(Debug, Clone, Copy)]
struct SearchTiming {
    /// 当前来源这么久没结果，就并行启动下一个来源（前一个失败则立即启动）
    hedge: Duration,
    /// 整次搜索最多等这么久，所有来源都失败或到时才报错
    total: Duration,
    /// 来源失败或被后启动的来源反超后，这段时间内排到后面；过后恢复原顺序，相当于再探测一次
    retry_after: Duration,
}

impl Default for SearchTiming {
    fn default() -> Self {
        Self {
            hedge: Duration::from_secs(3),
            total: Duration::from_secs(10),
            retry_after: Duration::from_secs(10 * 60),
        }
    }
}

/// 标签至少要有这么多人打才参与判断：个别用户误打的「剧场版」等标签不能把正篇当成特别篇
const MIN_TAG_VOTES: u32 = 3;
/// 标签票数还要达到条目最高票标签的这个比例（分母）：热门番里少数人打的标签
/// （如重制剧场版剧情的 TV 番「龙珠超 比鲁斯」上 7 票的「剧场版」，最高票 93）不算数
const TAG_SHARE: u32 = 4;

impl RawTag {
    fn trusted(&self, top: u32) -> bool {
        self.count.is_none_or(|n| n >= MIN_TAG_VOTES && n.saturating_mul(TAG_SHARE) >= top)
    }
}

#[derive(Deserialize)]
struct RawSubject {
    id: i64,
    #[serde(default, deserialize_with = "deserialize_text")]
    name: String,
    #[serde(default, deserialize_with = "deserialize_text")]
    name_cn: String,
    #[serde(default, deserialize_with = "deserialize_text")]
    summary: String,
    images: Option<RawImages>,
    /// v0 接口
    date: Option<String>,
    /// 旧版 calendar 接口
    air_date: Option<String>,
    air_weekday: Option<u8>,
    platform: Option<String>,
    rating: Option<RawRating>,
    collection: Option<RawCollection>,
    eps: Option<i64>,
    total_episodes: Option<i64>,
    #[serde(default)]
    tags: Vec<RawTag>,
    #[serde(default)]
    infobox: Vec<RawInfo>,
}

/// 条目信息框的一项；值可能是字符串，也可能是 `[{"v": …}]` 列表
#[derive(Deserialize)]
struct RawInfo {
    key: String,
    #[serde(default)]
    value: serde_json::Value,
}

/// 别名最多取这么多个
const MAX_ALIASES: usize = 12;

impl RawSubject {
    /// 信息框「片长」（「95分钟」「1小时52分」「15分」）换算成分钟；没写或认不出时为 None
    fn runtime_minutes(&self) -> Option<u32> {
        let info = self.infobox.iter().find(|i| i.key.trim() == "片长")?;
        let text = info.value.as_str()?;
        let numbers: Vec<u32> = text.split(|c: char| !c.is_ascii_digit()).filter_map(|n| n.parse().ok()).collect();
        // 「1小时52分」「1h52m」「1:52:00」都是先小时后分钟
        let hours = ["小时", "小時", "時間", "h", "H", ":"].iter().any(|w| text.contains(w));
        match (hours, numbers.as_slice()) {
            (true, [h, m, ..]) => Some(h * 60 + m),
            (true, [h]) => Some(h * 60),
            (false, [m, ..]) => Some(*m),
            _ => None,
        }
    }

    /// 信息框里的别名：用来确认按关键字搜到的资源是不是这部番（简繁异写、罗马音等）
    fn aliases(&self) -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        for info in self.infobox.iter().filter(|i| i.key.trim() == "别名") {
            let values: Vec<&str> = match &info.value {
                serde_json::Value::String(v) => vec![v.as_str()],
                serde_json::Value::Array(list) => list.iter().filter_map(|v| v.get("v").and_then(|v| v.as_str())).collect(),
                _ => Vec::new(),
            };
            for v in values.into_iter().map(normalize_text).map(|v| v.trim().to_owned()) {
                if usable_alias(&v) && !out.contains(&v) && v != self.name && v != self.name_cn && out.len() < MAX_ALIASES {
                    out.push(v);
                }
            }
        }
        out
    }
}

/// 过短的别名（尤其是英文缩写）容易误配其他番，不用
pub fn usable_alias(s: &str) -> bool {
    let n = crate::subscription::matching::normalize(s);
    n.chars().count() >= 2 && !(n.is_ascii() && n.len() < 4)
}

impl RawSubject {
    fn summary(&self) -> AnimeSummary {
        let images = self.images.as_ref();
        let cover = images
            .and_then(|i| i.large.clone().or_else(|| i.common.clone()))
            .filter(|s| !s.is_empty())
            .map(|u| card_cover(&https(u)));
        let air_date = self
            .date
            .clone()
            .or_else(|| self.air_date.clone())
            .filter(|d| !d.is_empty() && d != "0000-00-00");
        let air_weekday = self
            .air_weekday
            .filter(|w| (1..=7).contains(w))
            .or_else(|| air_date.as_deref().and_then(weekday_of));
        let rating = self.rating.as_ref();
        let collection = self.collection.as_ref();
        AnimeSummary {
            id: self.id,
            name: self.name.clone(),
            name_cn: self.name_cn.clone(),
            cover,
            air_date,
            air_weekday,
            score: rating.and_then(|r| r.score).filter(|s| *s > 0.0),
            rank: rating.and_then(|r| r.rank).filter(|r| *r > 0),
            eps: self.eps.filter(|e| *e > 0).or(self.total_episodes.filter(|e| *e > 0)),
            platform: self.platform.clone().filter(|p| !p.is_empty()),
            popularity: collection.map(|c| c.doing.unwrap_or(0) + c.wish.unwrap_or(0) / 4).unwrap_or(0),
            airing: None,
        }
    }
}

#[derive(Deserialize)]
struct RawPage<T> {
    data: Vec<T>,
    total: i64,
    offset: i64,
}

#[derive(Deserialize)]
struct RawCalendarDay {
    weekday: RawWeekday,
    items: Vec<RawSubject>,
}

#[derive(Deserialize)]
struct RawWeekday {
    id: u8,
}

#[derive(Deserialize)]
struct RawEpisode {
    id: i64,
    sort: f64,
    ep: Option<f64>,
    #[serde(default, deserialize_with = "deserialize_text")]
    name: String,
    #[serde(default, deserialize_with = "deserialize_text")]
    name_cn: String,
    airdate: Option<String>,
    duration: Option<String>,
}

#[derive(Deserialize)]
struct Relation {
    id: i64,
    #[serde(rename = "type")]
    kind: i64,
    relation: String,
}

fn neighbors(relations: &[Relation], label: &str) -> Vec<i64> {
    relations
        .iter()
        .filter(|r| r.relation == label && r.kind == SUBJECT_TYPE_ANIME)
        .map(|r| r.id)
        .collect()
}

pub fn direct_offset(episodes: &[Episode]) -> Option<i64> {
    let difference = |episode: &Episode| {
        let local = episode.ep?;
        let absolute = episode.sort;
        (local.fract() == 0.0 && absolute.fract() == 0.0 && local >= 1.0 && absolute >= local && absolute <= 4000.0).then_some((absolute - local) as i64)
    };
    let offset = difference(episodes.first()?)?;
    let complete = episodes
        .iter()
        .enumerate()
        .all(|(i, ep)| ep.ep == Some((i + 1) as f64) && difference(ep) == Some(offset));
    complete.then_some(offset)
}

/// 一部正篇在系列中的位置：第几季，以及在这一季里的集号偏移（分割放送的后半段接着前半段编号）
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SeriesPlace {
    pub season: u32,
    pub offset: u32,
}

/// [`Bangumi::series_root`] 的结果
#[derive(Debug, Clone)]
pub struct SeriesRoot {
    /// 系列第一季（衍生作品所属系列的第一季；没有正篇的剧场版系列为第一部）
    pub root: AnimeSummary,
    pub place: SeriesPlace,
    /// 本身是一季正篇
    pub regular: bool,
    /// 本身是剧场版正片：它自己的目录名「<片名> (<年份>)」
    pub film: Option<String>,
    /// 没有正篇的剧场版另起的剧名（原名，中文名），如「哥斯拉」；剧场版目录是「<剧名> 剧场版」
    pub folder: Option<(String, String)>,
}

/// 按播出顺序排好的各季正篇（第一项是系列第一季）各自的位置。后一部与前一部同季的情况：
/// - 后一部写着分段（「第2部分」「第2クール」「Part 2」「後半」「後編」），以分段为准；
/// - 两部写着同一个季数（「第三季 袭击篇」与「第三季 反击篇」）；
/// - 去掉季数与分段标记后与前一部同名（「科学与未来」与「科学与未来 第2部分」）；
/// - 这一季的第一部有自己的篇章名，后一部在它后面接着写（「千年血战篇」之后的「千年血战篇-诀别谭-」「千年血战篇-相克谭-」）。
///
/// 写着季数的按番名的季数（不少于上一季加一）；其余每部加一季。前一部集数未知时无法顺延编号，算作新的一季。
fn season_places(chain: &[RawSubject]) -> Vec<SeriesPlace> {
    use crate::subscription::matching::{has_later_part, season_number, strip_season};
    let marked = |s: &RawSubject| [s.name.as_str(), s.name_cn.as_str()].into_iter().find_map(season_number);
    let names = |s: &RawSubject| [strip_season(&s.name), strip_season(&s.name_cn)];
    let Some(root) = chain.first() else { return Vec::new() };
    let root_names = names(root);
    let mut places = vec![SeriesPlace {
        season: marked(root).unwrap_or(1),
        offset: 0,
    }];
    // 当前这一季的第一部
    let mut head = root;
    for pair in chain.windows(2) {
        let (prev, next) = (&pair[0], &pair[1]);
        let last = *places.last().expect("places");
        let eps = prev.eps.filter(|n| *n > 0).and_then(|n| u32::try_from(n).ok());
        // 任一名称写着后半段（「第2クール」「後編」）就与前一部同季，另一种语言写的「第二季」多半是把分段译成了季
        let later_part = [next.name.as_str(), next.name_cn.as_str()].into_iter().any(has_later_part);
        let same = match (marked(next), marked(prev)) {
            _ if later_part => true,
            (Some(n), p) => p == Some(n),
            (None, _) => {
                let (n, p, h) = (names(next), names(prev), names(head));
                // 同名要求两种语言都写了的都同名：原名「Show 2」、中文名都叫「秀」时不能只看中文名
                let both: Vec<usize> = (0..2).filter(|&i| !n[i].is_empty() && !p[i].is_empty()).collect();
                (!both.is_empty() && both.iter().all(|&i| same_title(&n[i], &p[i]))) || (0..2).any(|i| extends(&n[i], &h[i], &root_names[i]))
            }
        };
        places.push(match eps {
            Some(eps) if same => SeriesPlace {
                season: last.season,
                offset: last.offset + eps,
            },
            _ => {
                head = next;
                SeriesPlace {
                    season: marked(next).map_or(last.season + 1, |n| n.max(last.season + 1)),
                    offset: 0,
                }
            }
        });
    }
    places
}

fn same_title(a: &str, b: &str) -> bool {
    !a.is_empty() && a.to_lowercase() == b.to_lowercase()
}

/// `next` 在 `head` 的篇章名后面接着写（隔着空格、符号）。`head` 与系列第一季同名（没有自己的篇章名）时不算：
/// 「死神 千年血战篇」不是「死神」的后半段
fn extends(next: &str, head: &str, root: &str) -> bool {
    let (next, head) = (next.to_lowercase(), head.to_lowercase());
    !head.is_empty()
        && head != root.to_lowercase()
        && next
            .strip_prefix(head.as_str())
            .is_some_and(|rest| rest.starts_with(|c: char| !c.is_alphanumeric()))
}

fn date(value: Option<&str>) -> Option<NaiveDate> {
    NaiveDate::parse_from_str(value?, "%Y-%m-%d").ok()
}

fn is_regular_tv(subject: &RawSubject) -> bool {
    subject.platform.as_deref() == Some("TV") && !is_special(subject)
}

/// 能算作系列中一季的条目：TV 或 WEB 正篇。只有 1 集的（TV 特别篇，如「Extra Edition」）算衍生作品
/// 剧场版正片：Bangumi 放送类型为剧场版，且不是片长不足 40 分钟的短片（柯南的天文馆短片、「柯南vs基德」等也标着剧场版）。
/// 剧场版总集篇、联动作品由调用方按关联类型排除
fn is_film(subject: &RawSubject) -> bool {
    matches!(subject.platform.as_deref(), Some("剧场版" | "劇場版")) && subject.runtime_minutes().is_none_or(|m| m >= 40)
}

/// 显示用番名：中文名，没有时原名
fn display(subject: &RawSubject) -> &str {
    if subject.name_cn.trim().is_empty() { &subject.name } else { &subject.name_cn }
}

fn is_series_season(subject: &RawSubject) -> bool {
    let eps = subject.eps.filter(|e| *e > 0).or(subject.total_episodes.filter(|e| *e > 0));
    matches!(subject.platform.as_deref(), Some("TV" | "WEB")) && !is_special(subject) && eps != Some(1)
}

/// 回顾已播内容的特别编辑版（只在前传有多部正篇时用来排除）
fn is_recap(subject: &RawSubject) -> bool {
    [subject.name.as_str(), subject.name_cn.as_str()].into_iter().any(|s| {
        let lower = s.to_lowercase();
        [
            "特別編集",
            "特别编辑",
            "特別編集版",
            "柱合会議",
            "柱合会议",
            "振り返り",
            "memories",
            "digest",
            "ダイジェスト",
        ]
        .iter()
        .any(|tag| lower.contains(tag))
    })
}

/// 总集篇、剧场版、OVA 等
fn is_special(subject: &RawSubject) -> bool {
    [subject.name.as_str(), subject.name_cn.as_str()]
        .into_iter()
        .chain({
            let top = subject.tags.iter().filter_map(|tag| tag.count).max().unwrap_or(0);
            subject.tags.iter().filter(move |tag| tag.trusted(top)).map(|tag| tag.name.as_str())
        })
        .any(|s| {
            let lower = s.to_lowercase();
            // 英文标记按整词比较，避免「ROAD」「NOVA」这类番名被误判
            ["総集編", "总集篇", "總集篇", "总集编", "特別編", "特别篇", "劇場版", "剧场版"]
                .iter()
                .any(|tag| lower.contains(tag))
                || lower
                    .split(|c: char| !c.is_ascii_alphanumeric())
                    .any(|word| ["recap", "compilation", "ova", "oad"].contains(&word))
        })
}

fn full_tv(subject: &RawSubject, episodes: &[Episode]) -> Option<(i64, NaiveDate, NaiveDate)> {
    let eps = i64::try_from(episodes.len()).ok()?;
    if !is_regular_tv(subject) || subject.eps != Some(eps) {
        return None;
    }
    direct_offset(episodes)?;
    let start = date(subject.date.as_deref())?;
    let mut end = start;
    for episode in episodes {
        end = end.max(date(episode.airdate.as_deref())?);
    }
    Some((eps, start, end))
}

/// lain.bgm.tv 同时支持 https，统一升级以满足 CSP 和隐私要求。
fn https(url: String) -> String {
    match url.strip_prefix("http://") {
        Some(rest) => format!("https://{rest}"),
        None => url,
    }
}

/// 统一使用 Bangumi 图片缩放服务的 400px 宽版本：清晰度足够且体积小。
/// `https://lain.bgm.tv/pic/cover/l/xx.jpg` → `https://lain.bgm.tv/r/400/pic/cover/l/xx.jpg`
fn card_cover(url: &str) -> String {
    const HOST: &str = "https://lain.bgm.tv/";
    match url.strip_prefix(HOST) {
        Some(rest) if rest.starts_with("pic/cover/") => {
            // 旧版接口给出的是 c/m/s 等尺寸目录，换成原图目录 l 再交给缩放服务
            let path = rest["pic/cover/".len()..].split_once('/').map(|x| x.1).unwrap_or_default();
            format!("{HOST}r/400/pic/cover/l/{path}")
        }
        _ => url.to_owned(),
    }
}

fn weekday_of(date: &str) -> Option<u8> {
    use chrono::Datelike;
    chrono::NaiveDate::parse_from_str(date, "%Y-%m-%d")
        .ok()
        .map(|d| d.weekday().number_from_monday() as u8)
}

fn deserialize_text<'de, D: Deserializer<'de>>(deserializer: D) -> Result<String, D::Error> {
    let text = String::deserialize(deserializer)?;
    Ok(match decode_html_entities(&text) {
        Cow::Borrowed(_) => text,
        Cow::Owned(decoded) => decoded,
    })
}

pub(crate) fn decode_html_entities(text: &str) -> Cow<'_, str> {
    static ENTITY: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"&(?:amp|lt|gt|quot|apos|nbsp|#[0-9]+|#[xX][0-9a-fA-F]+);").expect("regex"));

    // 逐个解码，保留裸写的 &、未知实体和无效数字引用。解码结果不再参与匹配。
    ENTITY.replace_all(text, |m: &regex::Captures<'_>| {
        let entity = &m[0];
        let input = if entity.starts_with("&#X") {
            Cow::Owned(entity.to_ascii_lowercase())
        } else {
            Cow::Borrowed(entity)
        };
        unescape_with(&input, |name| if name == "nbsp" { Some("\u{a0}") } else { resolve_xml_entity(name) })
            .unwrap_or(Cow::Borrowed(entity))
            .into_owned()
    })
}

/// 统一换行并合并多余空行。
fn normalize_text(s: &str) -> String {
    let s = s.replace("\r\n", "\n").replace('\r', "\n");
    let mut out = String::with_capacity(s.len());
    let mut blank = 0;
    for line in s.lines() {
        if line.trim().is_empty() {
            blank += 1;
            continue;
        }
        if !out.is_empty() {
            out.push_str(if blank > 0 { "\n\n" } else { "\n" });
        }
        blank = 0;
        out.push_str(line.trim_end());
    }
    out
}

/// 季度起始月：1 冬、4 春、7 夏、10 秋。
pub fn season_start_month(season: u8) -> Option<u8> {
    match season {
        1 => Some(1),
        2 => Some(4),
        3 => Some(7),
        4 => Some(10),
        _ => None,
    }
}

impl Bangumi {
    pub fn new(http: Arc<Http>) -> Self {
        Self {
            data: super::bangumi_data::BangumiData::new(http.clone()),
            http,
            last_request: Mutex::new(None),
            progress: StdMutex::new(HashMap::new()),
            next_progress_id: AtomicU64::new(0),
            official_down_at: StdMutex::new(None),
            official_api: API.to_owned(),
            official_next: NEXT_API.to_owned(),
            search_down_at: StdMutex::new(HashMap::new()),
            search_timing: SearchTiming::default(),
            refresh_failed: StdMutex::new(HashMap::new()),
            fetches: StdMutex::new(HashMap::new()),
        }
    }

    fn official_down(&self) -> bool {
        let at = *self.official_down_at.lock().unwrap_or_else(|e| e.into_inner());
        at.is_some_and(|t| t.elapsed() < OFFICIAL_RETRY_AFTER)
    }

    fn mark_official(&self, reachable: bool) {
        *self.official_down_at.lock().unwrap_or_else(|e| e.into_inner()) = (!reachable).then(Instant::now);
    }

    /// 官方接口最近连不上（之后还没连通过）：界面据此提示科学上网或切换备用源，有备用源时封面也先走备用源
    pub fn official_unreachable(&self) -> bool {
        self.official_down()
    }

    /// 外部得知的官方连通情况：网络检测的结果，或代理变了（之前的「连不上」不再作数，下次请求重新试官方）
    pub fn set_official_reachable(&self, reachable: bool) {
        self.mark_official(reachable);
        self.search_down_at.lock().unwrap_or_else(|e| e.into_inner()).clear();
        self.refresh_failed.lock().unwrap_or_else(|e| e.into_inner()).clear();
    }

    /// 试连一次官方接口（单个条目，一次小请求）并据此更新连通状态，返回是否仍连不上。
    /// 「连不上」弹窗点「确定」时用：页面数据可能全在缓存里，单靠重取页面不会访问官方
    pub async fn probe_official(&self) -> bool {
        self.throttle().await;
        let unreachable = matches!(
            self.http.try_get_text(&health_url(&self.official_api)).await,
            Err(f) if f.kind == FailKind::Unreachable
        );
        self.mark_official(!unreachable);
        // 用户主动重试：刚失败过的资料也重新请求，不受 [`REFRESH_RETRY_AFTER`] 限制
        self.refresh_failed.lock().unwrap_or_else(|e| e.into_inner()).clear();
        unreachable
    }

    /// 请求 Bangumi 接口。没有备用源时只走官方：连不上或超时立即报错（不再重试干等），提示科学上网或切换备用源；
    /// 服务端暂时出错（429、5xx）照常重试。有备用源时官方只试一次：
    /// 连不上或超时就换备用源，并在之后一段时间先走备用源；服务端暂时出错只这一次换源；
    /// 4xx 说明请求本身有问题，不换源。返回内容里的图片地址统一为官方域名。
    async fn request(&self, path: &str, body: Option<&serde_json::Value>) -> AppResult<String> {
        let track = self.track_fetch(path);
        let result = self.send(path, body, &track).await;
        if result.is_err() {
            track.keep_failure();
        }
        result
    }

    fn track_fetch<'a>(&'a self, path: &'a str) -> FetchTrack<'a> {
        let id = self.next_progress_id.fetch_add(1, Ordering::Relaxed);
        let mut map = self.fetches.lock().unwrap_or_else(|e| e.into_inner());
        map.retain(|_, r| r.active.is_some() || r.updated.elapsed() < FETCH_RECORD_KEEP);
        map.insert(
            path.to_owned(),
            FetchRecord {
                id,
                active: Some(FetchSource::Official),
                official: None,
                mirror: None,
                updated: Instant::now(),
            },
        );
        FetchTrack { map: &self.fetches, path, id }
    }

    /// 一部番的条目与章节访问到哪一步了：优先报正在访问的，其次报最近失败的；都没有时为 `None`。只读本机记录
    pub fn fetch_status(&self, id: i64) -> Option<FetchStatus> {
        let subject = format!("/v0/subjects/{id}");
        let episodes = format!("/v0/episodes?subject_id={id}&type=0&");
        let map = self.fetches.lock().unwrap_or_else(|e| e.into_inner());
        map.iter()
            .filter_map(|(path, r)| {
                let part = if *path == subject {
                    FetchPart::Subject
                } else if path.starts_with(&episodes) {
                    FetchPart::Episodes
                } else {
                    return None;
                };
                Some(FetchStatus {
                    part,
                    active: r.active,
                    official: r.official,
                    mirror: r.mirror,
                })
            })
            .min_by_key(|s| (s.active.is_none(), s.part))
    }

    /// 用户手动重试一部番：忘掉它的失败记录，下次更新重新请求
    pub fn forget_failures(&self, id: i64) {
        let subject = format!("/v0/subjects/{id}");
        let episodes = format!("/v0/episodes?subject_id={id}&");
        let mine = |path: &str| path == subject || path.starts_with(&episodes);
        self.refresh_failed.lock().unwrap_or_else(|e| e.into_inner()).retain(|path, _| !mine(path));
        self.fetches
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .retain(|path, r| r.active.is_some() || !mine(path));
    }

    async fn send(&self, path: &str, body: Option<&serde_json::Value>, track: &FetchTrack<'_>) -> AppResult<String> {
        let official = format!("{}{path}", self.official_api);
        // 请求期间改了代理或备用源：旧设置下的结果不再改写官方连通状态
        let generation = self.http.generation();
        let mark_official = |reachable| {
            if self.http.generation() == generation {
                self.mark_official(reachable);
            }
        };
        let try_official = || async {
            track.begin(FetchSource::Official);
            self.throttle().await;
            let result = match body {
                Some(b) => self.http.try_post_json_text(&official, b).await,
                None => self.http.try_get_text(&official).await,
            };
            let result = result.and_then(|text| ensure_json(text).map_err(|error| bad_content(FailKind::Server, error)));
            if let Err(f) = &result {
                track.failed(FetchSource::Official, f.issue);
            }
            result
        };
        let Some(mirror) = self.http.bangumi_mirror() else {
            // 最多 3 次，按指数退避；只有服务端暂时出错（429、5xx）才重试
            let mut delay = Duration::from_millis(500);
            let mut attempt = 0;
            loop {
                match try_official().await {
                    Ok(text) => {
                        mark_official(true);
                        return Ok(text);
                    }
                    Err(f) if f.kind == FailKind::Unreachable => {
                        tracing::warn!(path, error = %f.error, "官方 Bangumi 接口连不上，且未设置备用数据源");
                        mark_official(false);
                        return Err(official_unreachable_error());
                    }
                    Err(f) if f.kind == FailKind::Request || attempt == 2 => return Err(f.error),
                    Err(_) => {}
                }
                attempt += 1;
                tokio::time::sleep(delay).await;
                delay *= 3;
            }
        };
        let via_mirror = || async {
            let url = format!("{}{path}", mirror.api);
            let mut delay = Duration::from_millis(500);
            let mut attempt = 0;
            track.begin(FetchSource::Mirror);
            loop {
                self.throttle().await;
                let started = Instant::now();
                let result = match body {
                    Some(b) => self.http.try_post_json_text(&url, b).await,
                    None => self.http.try_get_text(&url).await,
                };
                match result.and_then(|text| ensure_json(text).map_err(|error| bad_content(FailKind::Request, error))) {
                    Ok(text) => return Ok(canonical_body(text, mirror.image.as_deref())),
                    Err(f) => {
                        track.failed(FetchSource::Mirror, f.issue);
                        // 瞬间断开、429、5xx 重试；等到超时的不重试，否则三次超时要干等一分半
                        if f.kind == FailKind::Request || attempt == 2 || started.elapsed() > MIRROR_RETRY_WITHIN {
                            return Err(f.error);
                        }
                    }
                }
                attempt += 1;
                tokio::time::sleep(delay).await;
                delay *= 3;
            }
        };
        if self.official_down() {
            match via_mirror().await {
                Err(AppError::Network(_)) => {}
                other => return other,
            }
            let result = try_official().await;
            if result.is_ok() {
                mark_official(true);
            }
            return result.map_err(|f| f.error);
        }
        match try_official().await {
            Ok(text) => Ok(text),
            Err(f) if f.kind == FailKind::Request => Err(f.error),
            Err(f) => {
                tracing::warn!(path, error = %f.error, "官方 Bangumi 接口不可用，改用备用数据源");
                if f.kind == FailKind::Unreachable {
                    mark_official(false);
                }
                via_mirror().await
            }
        }
    }

    async fn throttle(&self) {
        let mut last = self.last_request.lock().await;
        if let Some(at) = *last {
            let elapsed = at.elapsed();
            if elapsed < MIN_INTERVAL {
                tokio::time::sleep(MIN_INTERVAL - elapsed).await;
            }
        }
        *last = Some(Instant::now());
    }

    /// 正在获取的列表的进度；不在获取中时为 `None`
    pub fn progress(&self, key: &str) -> Option<ListProgress> {
        self.progress.lock().unwrap_or_else(|e| e.into_inner()).get(key).map(|(_, p)| p.clone())
    }

    fn track(&self, key: String) -> ProgressGuard<'_> {
        let id = self.next_progress_id.fetch_add(1, Ordering::Relaxed);
        ProgressGuard { map: &self.progress, key, id }
    }

    /// `refresh` 为假时缓存优先（有缓存就直接用）；为真时超过 `ttl` 才请求，请求失败回退到旧缓存
    async fn get_entry(&self, path: &str, ttl: Duration, refresh: bool) -> AppResult<(String, i64)> {
        // 缓存键始终用官方地址：换不换备用源都命中同一份缓存
        let url = format!("{API}{path}");
        self.http.forget_invalid_json(&url).await;
        self.http.cached_entry(&url, ttl, !refresh, || self.request(path, None)).await
    }

    /// 只取本地缓存（不论新旧），没有就返回 `None`，不发请求
    async fn cache_only(&self, path: &str) -> Option<(String, i64)> {
        self.http.cached_row(&format!("{API}{path}")).await
    }

    async fn get(&self, path: &str, ttl: Duration) -> AppResult<String> {
        Ok(self.read(path, ttl, Read::Refresh).await?.0)
    }

    /// 读一个资料接口。更新失败会退回旧缓存；刚失败过的接口在 [`REFRESH_RETRY_AFTER`] 内直接给旧缓存。
    /// 没有旧缓存时总会请求，不受上次失败影响
    async fn read(&self, path: &str, ttl: Duration, read: Read) -> AppResult<(String, i64)> {
        if read == Read::Local {
            return self.cache_only(path).await.ok_or(AppError::NotFound);
        }
        let generation = self.http.generation();
        let failed = |map: &HashMap<String, (Instant, u64)>| map.get(path).is_some_and(|(at, g)| *g == generation && at.elapsed() < REFRESH_RETRY_AFTER);
        if failed(&self.refresh_failed.lock().unwrap_or_else(|e| e.into_inner()))
            && let Some(row) = self.cache_only(path).await
        {
            return Ok(row);
        }
        let entry = self.get_entry(path, ttl, true).await?;
        let mut map = self.refresh_failed.lock().unwrap_or_else(|e| e.into_inner());
        map.retain(|_, (at, _)| at.elapsed() < REFRESH_RETRY_AFTER);
        // 请求过、拿回来的仍是过期内容：说明这次更新失败了
        if expired(entry.1, ttl) {
            map.insert(path.to_owned(), (Instant::now(), generation));
        } else {
            map.remove(path);
        }
        Ok(entry)
    }

    pub async fn calendar(&self, fetch: Fetch) -> AppResult<Cached<Vec<CalendarDay>>> {
        let guard = self.track(CALENDAR_PROGRESS_KEY.to_owned());
        guard.set(ListProgress {
            done: 0,
            total: 1,
            ..Default::default()
        });
        let (body, fetched_at) = self.get_entry("/calendar", fetch.ttl(LIST_TTL), fetch != Fetch::Cached).await?;
        drop(guard);
        let days: Vec<RawCalendarDay> = serde_json::from_str(&body)?;
        let mut data: Vec<CalendarDay> = days
            .into_iter()
            .map(|d| CalendarDay {
                weekday: d.weekday.id,
                items: d.items.iter().map(RawSubject::summary).collect(),
            })
            .collect();
        // 往季列表只读缓存，由后台预加载每周更新：打开时间表不会因此多发请求或变慢
        let mut earlier = Vec::new();
        for (year, season) in previous_seasons(CARRYOVER_SEASONS) {
            if let Ok(Some((list, _))) = self.load_season(year, season, CAT_TV, Load::CacheOnly).await {
                earlier.extend(list);
            }
        }
        self.data.annotate(&mut earlier);
        merge_carryover(&mut data, earlier, chrono::Local::now().date_naive());
        // 放送表接口不给类型与集数：从当季 TV、WEB 列表的缓存里补，界面据此标出 WEB 短片等非 TV 条目
        let (year, season) = current_season();
        let mut known = HashMap::new();
        for cat in [CAT_TV, CAT_WEB] {
            if let Ok(Some((list, _))) = self.load_season(year, season, cat, Load::CacheOnly).await {
                known.extend(list.into_iter().map(|a| (a.id, a)));
            }
        }
        fill_from_lists(&mut data, &known);
        for day in &mut data {
            self.data.annotate(&mut day.items);
        }
        Ok(Cached::new(data, fetched_at, LIST_TTL))
    }

    /// 某季度的 TV 动画，按热度排序。
    pub async fn season(&self, year: u16, season: u8, fetch: Fetch) -> AppResult<Cached<Vec<AnimeSummary>>> {
        let ttl = season_ttl(year, season);
        let (mut data, fetched_at) = self.load_season(year, season, CAT_TV, Load::Network(fetch)).await?.expect("联网读取总有结果");
        self.data.annotate(&mut data);
        Ok(Cached::new(data, fetched_at, ttl))
    }

    /// 某季度某分类（如 [`CAT_WEB`]）的列表，只供后台预加载补全放送表用
    pub async fn warm_category(&self, year: u16, season: u8, cat: u8) -> AppResult<()> {
        self.load_season(year, season, cat, Load::Network(Fetch::Refresh)).await.map(|_| ())
    }

    /// 只读缓存时，缺任何一页就返回 `None`
    async fn load_season(&self, year: u16, season: u8, cat: u8, load: Load) -> AppResult<Option<(Vec<AnimeSummary>, i64)>> {
        let month = season_start_month(season).ok_or_else(|| AppError::validation("season", "季度无效"))?;
        if !(1990..=2100).contains(&year) {
            return Err(AppError::validation("year", "年份无效"));
        }
        // WEB 短片列表只用来给放送表标类型，变化不影响主要内容：一天更新一次就够
        let ttl = if cat == CAT_WEB {
            season_ttl(year, season).max(WEB_LIST_TTL)
        } else {
            season_ttl(year, season)
        };
        let guard = (cat == CAT_TV && matches!(load, Load::Network(_))).then(|| self.track(season_progress_key(year, season)));
        // 每月的页数：第一页返回后才知道，之前按一页估计
        let mut month_pages = [None::<u32>; 3];
        let mut done = 0u32;
        let report = |month_pages: &[Option<u32>; 3], done: u32, all: &[AnimeSummary]| {
            if let Some(g) = &guard {
                let total = month_pages.iter().map(|p| p.unwrap_or(1)).sum::<u32>().max(done);
                // 已取到的部分按最终的规则排好、补上放送信息，界面直接显示
                let mut preview = all.to_vec();
                preview.sort_by_key(|a| std::cmp::Reverse(a.popularity));
                self.data.annotate(&mut preview);
                g.set(ListProgress {
                    done,
                    total,
                    items: all.len() as u32,
                    preview,
                });
            }
        };
        report(&month_pages, 0, &[]);
        let mut all: Vec<AnimeSummary> = Vec::new();
        // 由多页拼成：以最旧的一页为准
        let mut fetched_at = i64::MAX;
        // 接口按开播月份筛选：季度内三个月都要取
        for (i, month) in (month..month + 3).enumerate() {
            let mut offset = 0;
            // 一个月通常不超过 200 部，设置上限防止异常数据导致无限翻页
            while offset < 300 {
                // 不能按排名排序：Bangumi 会只返回已有排名的条目，新番、短片大多还没有排名；热度排序在本地做
                let path = format!("/v0/subjects?type={SUBJECT_TYPE_ANIME}&cat={cat}&year={year}&month={month}&sort=date&limit=50&offset={offset}");
                let (body, at) = match load {
                    Load::Network(fetch) => self.get_entry(&path, fetch.ttl(ttl), fetch != Fetch::Cached).await?,
                    Load::CacheOnly => match self.cache_only(&path).await {
                        Some(entry) => entry,
                        None => return Ok(None),
                    },
                };
                fetched_at = fetched_at.min(at);
                let page: RawPage<RawSubject> = serde_json::from_str(&body)?;
                let n = page.data.len() as i64;
                for s in page.data.iter().map(RawSubject::summary) {
                    if !all.iter().any(|a| a.id == s.id) {
                        all.push(s);
                    }
                }
                offset += n;
                done += 1;
                // 与翻页上限一致：一个月最多 6 页
                month_pages[i].get_or_insert(((page.total.max(1) + 49) / 50).min(6) as u32);
                report(&month_pages, done, &all);
                if n == 0 || offset >= page.total {
                    break;
                }
            }
        }
        all.sort_by_key(|a| std::cmp::Reverse(a.popularity));
        Ok(Some((all, fetched_at)))
    }

    /// 按名称搜索动画。`web` 为假时不返回 WEB 类条目（设置「Bangumi 网络动画」，默认关闭）；
    /// WEB 条目只出现在搜索里，不进季度页与放送表
    pub async fn search(&self, keyword: &str, offset: i64, web: bool) -> AppResult<Page<AnimeSummary>> {
        let keyword = keyword.trim();
        if keyword.is_empty() || keyword.chars().count() > 100 {
            return Err(AppError::validation("keyword", "请输入 1 到 100 个字符"));
        }
        let body = json!({ "keyword": keyword, "sort": "match", "filter": { "type": [SUBJECT_TYPE_ANIME], "nsfw": false } });
        let start = offset.max(0);
        let (mut next, mut total, mut items) = (start, 0, Vec::new());
        // 过滤掉 WEB 后一页可能所剩无几甚至为空：最多再往后取两页，凑出可显示的结果；
        // 下一页从原始结果里实际取到的位置接着取，不重复也不遗漏
        for _ in 0..SEARCH_MAX_PAGES {
            let path = format!("/v0/search/subjects?limit={SEARCH_PAGE}&offset={next}");
            let key = format!("{API}{path}#{body}");
            let text = self.http.cached(&key, Duration::from_secs(3600), || self.search_page(next, &body)).await?;
            let page: RawPage<RawSubject> = serde_json::from_str(&text)?;
            total = page.total;
            next += page.data.len() as i64;
            items.extend(
                page.data
                    .iter()
                    .filter(|s| web || s.platform.as_deref() != Some("WEB"))
                    .map(RawSubject::summary),
            );
            if !items.is_empty() || page.data.is_empty() || next >= total {
                break;
            }
        }
        Ok(Page {
            items,
            total,
            offset: start,
            next_offset: (next < total && next > start).then_some(next),
        })
    }

    /// 本次搜索的来源顺序：按默认优先级，最近失败或被反超的排到后面
    fn search_sources(&self, has_mirror: bool) -> Vec<SearchSource> {
        let down = self.search_down_at.lock().unwrap_or_else(|e| e.into_inner());
        let mut sources: Vec<_> = [SearchSource::OfficialV0, SearchSource::MirrorV0, SearchSource::OfficialP1]
            .into_iter()
            .filter(|s| has_mirror || *s != SearchSource::MirrorV0)
            .collect();
        sources.sort_by_key(|s| down.get(s).is_some_and(|t| t.elapsed() < self.search_timing.retry_after));
        sources
    }

    /// 记下来源是否可用；请求期间改了代理或备用源（`generation` 变了）则不记，旧设置下的结果不作数
    fn mark_search_source(&self, generation: u64, source: SearchSource, ok: bool) {
        if self.http.generation() != generation {
            return;
        }
        let mut down = self.search_down_at.lock().unwrap_or_else(|e| e.into_inner());
        if ok {
            down.remove(&source);
        } else {
            down.insert(source, Instant::now());
        }
    }

    /// 向一个来源取一页搜索结果，统一成 v0 格式；内容不像搜索结果（如以 200 返回的 404）算服务端出错
    async fn search_from(&self, source: SearchSource, mirror: Option<&MirrorHosts>, offset: i64, body: &serde_json::Value) -> Result<String, Failure> {
        let server = |error| bad_content(FailKind::Server, error);
        let v0_path = format!("/v0/search/subjects?limit={SEARCH_PAGE}&offset={offset}");
        self.throttle().await;
        let text = match (source, mirror) {
            (SearchSource::OfficialV0, _) => {
                let text = self.http.try_post_json_text(&format!("{}{v0_path}", self.official_api), body).await?;
                ensure_json(text).map_err(server)?
            }
            (SearchSource::MirrorV0, Some(m)) => {
                let text = self.http.try_post_json_text(&format!("{}{v0_path}", m.api), body).await?;
                canonical_body(ensure_json(text).map_err(server)?, m.image.as_deref())
            }
            (SearchSource::MirrorV0, None) => return Err(server(AppError::Network("未设置备用数据源".into()))),
            // p1 只走官方：备用源不转发 /p1（以 200 返回 404 内容）
            (SearchSource::OfficialP1, _) => {
                let url = format!("{}/p1/search/subjects?limit={SEARCH_PAGE}&offset={offset}", self.official_next);
                let text = self.http.try_post_json_text(&url, body).await?;
                p1_search_to_v0(&ensure_json(text).map_err(server)?, offset).map_err(server)?
            }
        };
        serde_json::from_str::<RawPage<serde::de::IgnoredAny>>(&text).map_err(|_| server(AppError::Network("搜索结果格式不对".into())))?;
        Ok(text)
    }

    /// 取一页原始搜索结果（v0 格式）。按 [`Self::search_sources`] 的顺序启动来源：
    /// 当前来源 `hedge` 内没结果就并行启动下一个，失败则立即启动下一个；任一来源成功即返回，其余请求随之取消。
    /// 所有来源都失败或到 `total` 才报错：官方连不上（又没有备用源）提示科学上网或切换备用源，否则提示官方搜索接口异常
    async fn search_page(&self, offset: i64, body: &serde_json::Value) -> AppResult<String> {
        type SourceFuture<'a> = Pin<Box<dyn Future<Output = Result<String, Failure>> + Send + 'a>>;
        let timing = self.search_timing;
        let mirror = self.http.bangumi_mirror();
        let generation = self.http.generation();
        let mut queue = self.search_sources(mirror.is_some()).into_iter().peekable();
        let mut running: Vec<(SearchSource, SourceFuture<'_>)> = Vec::new();
        // 有来源给出了服务端的回应（不是连不上）：说明官方或备用源连得上，只是搜索接口异常
        let mut answered = false;
        let hedge = tokio::time::sleep(Duration::ZERO);
        let total = tokio::time::sleep(timing.total);
        tokio::pin!(hedge, total);
        loop {
            if running.is_empty() && queue.peek().is_none() {
                break;
            }
            let next = std::future::poll_fn(|cx| {
                for (i, (_, fut)) in running.iter_mut().enumerate() {
                    if let Poll::Ready(result) = fut.as_mut().poll(cx) {
                        return Poll::Ready((i, result));
                    }
                }
                Poll::Pending
            });
            tokio::select! {
                _ = &mut hedge, if queue.peek().is_some() => {
                    let source = queue.next().expect("peeked");
                    running.push((source, Box::pin(self.search_from(source, mirror.as_ref(), offset, body))));
                    hedge.as_mut().reset(tokio::time::Instant::now() + timing.hedge);
                }
                (i, result) = next => {
                    let (source, _) = running.remove(i);
                    match result {
                        Ok(text) => {
                            self.mark_search_source(generation, source, true);
                            // 先启动却被反超的来源：慢，之后排到后面
                            for (slow, _) in running.iter().take(i) {
                                tracing::info!(source = ?slow, "搜索来源响应慢，之后先试其他来源");
                                self.mark_search_source(generation, *slow, false);
                            }
                            // p1 在另一个域名（next.bgm.tv），连得上不代表 api.bgm.tv 连得上
                            if source == SearchSource::OfficialV0 && self.http.generation() == generation {
                                self.mark_official(true);
                            }
                            return Ok(text);
                        }
                        Err(f) => {
                            tracing::warn!(source = ?source, error = %f.error, "搜索来源失败");
                            self.mark_search_source(generation, source, false);
                            answered |= f.kind != FailKind::Unreachable;
                            // 失败了就不必等对冲间隔，立即启动下一个
                            hedge.as_mut().reset(tokio::time::Instant::now());
                        }
                    }
                }
                _ = &mut total => {
                    tracing::warn!(pending = ?running.iter().map(|(s, _)| *s).collect::<Vec<_>>(), "搜索超时");
                    for (source, _) in &running {
                        self.mark_search_source(generation, *source, false);
                    }
                    break;
                }
            }
        }
        if mirror.is_none() && !answered {
            if self.http.generation() == generation {
                self.mark_official(false);
            }
            Err(official_unreachable_error())
        } else {
            Err(search_down_error())
        }
    }

    /// 番剧详情：过期的部分先更新，更新失败用旧缓存
    pub async fn detail(&self, id: i64) -> AppResult<AnimeDetail> {
        Ok(self.detail_entry(id).await?.data)
    }

    /// 同 [`Self::detail`]，另说明资料的新旧
    pub async fn detail_entry(&self, id: i64) -> AppResult<Cached<AnimeDetail>> {
        let subject = self.subject_entry(id, Read::Refresh).await?;
        let episodes = self.episode_entry(id, 10, 0, Read::Refresh).await;
        Ok(self.assemble(id, subject, episodes))
    }

    /// 只用本地缓存（不论新旧）拼出详情，不发请求；没有条目缓存时为 `None`
    pub async fn detail_cached(&self, id: i64) -> Option<Cached<AnimeDetail>> {
        let subject = self.subject_entry(id, Read::Local).await.ok()?;
        let episodes = self.episode_entry(id, 10, 0, Read::Local).await;
        Some(self.assemble(id, subject, episodes))
    }

    /// 本地什么都没有时第一次打开：等条目资料；章节最多再等 [`FIRST_PAINT_WAIT`]，没等到就先不带章节
    pub async fn detail_first(&self, id: i64) -> AppResult<Cached<AnimeDetail>> {
        let subject = self.subject_entry(id, Read::Refresh).await?;
        let episodes = self.episodes_first(id).await.ok_or_else(|| AppError::Network("章节暂未取到".into()));
        Ok(self.assemble(id, subject, episodes))
    }

    fn assemble(&self, id: i64, (subject, subject_at): (RawSubject, i64), episodes: AppResult<(Vec<Episode>, i64)>) -> Cached<AnimeDetail> {
        let mut stale = expired(subject_at, SUBJECT_TTL);
        let mut fetched_at = subject_at;
        let episodes = match episodes {
            Ok((list, at)) => {
                stale |= expired(at, EPISODES_TTL);
                fetched_at = fetched_at.min(at);
                list
            }
            Err(e) => {
                // 只读缓存时没有章节是正常情况，不记警告
                if !matches!(e, AppError::NotFound) {
                    tracing::warn!(id, error = %e, "获取剧集列表失败");
                }
                stale = true;
                Vec::new()
            }
        };
        let mut base = [subject.summary()];
        self.data.annotate(&mut base);
        let [base] = base;
        let data = AnimeDetail {
            base,
            summary: normalize_text(&subject.summary),
            tags: subject.tags.iter().take(12).map(|t| t.name.clone()).collect(),
            aliases: subject.aliases(),
            episodes,
        };
        Cached { data, fetched_at, stale }
    }

    async fn subject(&self, id: i64) -> AppResult<RawSubject> {
        Ok(self.subject_entry(id, Read::Refresh).await?.0)
    }

    async fn subject_entry(&self, id: i64, read: Read) -> AppResult<(RawSubject, i64)> {
        let (body, at) = self.read(&format!("/v0/subjects/{id}"), SUBJECT_TTL, read).await?;
        Ok((serde_json::from_str(&body)?, at))
    }

    /// 播放目录用的条目信息与章节。`cache_first` 为真时只用本地缓存（不论新旧），缺的部分仅在 `unknown`
    /// （这部番在本地没有任何资料）时短暂等一下网络；为假时更新过期的部分，每项最多等 `limit`，超时或失败都退回旧缓存
    pub async fn catalog_parts(&self, id: i64, cache_first: bool, unknown: bool, limit: Duration) -> CatalogParts {
        let (subject, mains, specials) = if cache_first {
            let subject = async {
                match self.subject_entry(id, Read::Local).await {
                    Ok(hit) => Some(hit),
                    Err(_) if !unknown => None,
                    Err(_) => within(FIRST_PAINT_WAIT, self.subject_entry(id, Read::Refresh)).await,
                }
            };
            let mains = async {
                match self.episode_entry(id, 10, 0, Read::Local).await {
                    Ok(hit) => Some(hit),
                    Err(_) if !unknown => None,
                    Err(_) => self.episodes_first(id).await,
                }
            };
            // 特别篇多数没有缓存，也不影响正片播放：不等，随后更新时补上
            let specials = async { self.episode_entry(id, 2, 1, Read::Local).await.ok() };
            tokio::join!(subject, mains, specials)
        } else {
            let subject = async {
                match within(limit, self.subject_entry(id, Read::Refresh)).await {
                    Some(hit) => Some(hit),
                    None => self.subject_entry(id, Read::Local).await.ok(),
                }
            };
            let chapters = |max_pages, kind| async move {
                match within(limit, self.episode_entry(id, max_pages, kind, Read::Refresh)).await {
                    Some(hit) => Some(hit),
                    None => self.episode_entry(id, max_pages, kind, Read::Local).await.ok(),
                }
            };
            tokio::join!(subject, chapters(10, 0), chapters(2, 1))
        };
        let old = |at: Option<i64>, ttl| at.is_none_or(|at| expired(at, ttl));
        let ats = [subject.as_ref().map(|x| x.1), mains.as_ref().map(|x| x.1), specials.as_ref().map(|x| x.1)];
        CatalogParts {
            stale: old(ats[0], SUBJECT_TTL) || old(ats[1], EPISODES_TTL) || old(ats[2], EPISODES_TTL),
            fetched_at: ats.into_iter().flatten().min().unwrap_or(0),
            summary: subject.map(|x| x.0.summary()),
            mains: mains.map(|x| x.0),
            specials: specials.map(|x| x.0).unwrap_or_default(),
        }
    }

    /// 正片章节，最多等 [`FIRST_PAINT_WAIT`]
    async fn episodes_first(&self, id: i64) -> Option<(Vec<Episode>, i64)> {
        within(FIRST_PAINT_WAIT, self.episode_entry(id, 10, 0, Read::Refresh)).await
    }

    async fn relations(&self, id: i64) -> AppResult<Vec<Relation>> {
        let body = self.get(&format!("/v0/subjects/{id}/subjects"), SUBJECT_TTL).await?;
        Ok(serde_json::from_str(&body)?)
    }

    pub async fn episodes(&self, id: i64) -> AppResult<Vec<Episode>> {
        self.episode_pages(id, 10, 0).await
    }

    /// 特别篇章节（Bangumi 章节类型 1：SP、OVA 等），播放目录单独补查；不计入订阅与放送统计
    pub async fn special_episodes(&self, id: i64) -> AppResult<Vec<Episode>> {
        self.episode_pages(id, 2, 1).await
    }

    async fn episode_pages(&self, id: i64, max_pages: usize, kind: u8) -> AppResult<Vec<Episode>> {
        Ok(self.episode_entry(id, max_pages, kind, Read::Refresh).await?.0)
    }

    /// 章节列表与抓取时间（由多页拼成时取最旧的一页）
    async fn episode_entry(&self, id: i64, max_pages: usize, kind: u8, read: Read) -> AppResult<(Vec<Episode>, i64)> {
        let (mut episodes, mut ids, mut total) = (Vec::new(), HashSet::new(), None);
        let mut fetched_at = i64::MAX;
        for _ in 0..max_pages {
            let path = format!("/v0/episodes?subject_id={id}&type={kind}&limit=200&offset={}", episodes.len());
            let (body, at) = self.read(&path, EPISODES_TTL, read).await?;
            fetched_at = fetched_at.min(at);
            let page: RawPage<RawEpisode> = serde_json::from_str(&body)?;
            if page.offset != episodes.len() as i64 || total.is_some_and(|n| n != page.total) {
                break;
            }
            total = Some(page.total);
            let empty = page.data.is_empty();
            for e in page.data {
                if !ids.insert(e.id) {
                    return Err(AppError::Network("Bangumi 章节分页重复".into()));
                }
                episodes.push(Episode {
                    id: e.id,
                    sort: e.sort,
                    ep: e.ep,
                    name: e.name,
                    name_cn: e.name_cn,
                    airdate: e.airdate.filter(|d| !d.is_empty()),
                    duration: e.duration.filter(|d| !d.is_empty()),
                });
            }
            if episodes.len() as i64 == page.total {
                episodes.sort_by(|a, b| a.sort.total_cmp(&b.sort));
                return Ok((episodes, fetched_at));
            }
            if empty || episodes.len() as i64 > page.total {
                break;
            }
        }
        Err(AppError::Network("Bangumi 章节分页不完整".into()))
    }

    /// 已重编号的 TV 季度沿唯一且互相印证的关系追溯，每跳最多请求三个页面。
    pub async fn chain_offset(&self, id: i64) -> AppResult<Option<i64>> {
        const MAX_HOPS: usize = 4;
        let today = Utc::now().date_naive();
        let subject = self.subject(id).await?;
        let Some(mut before) = date(subject.date.as_deref()).filter(|_| is_regular_tv(&subject)) else {
            // 不是普通 TV 季度时推不出续作偏移；但根本没有前传的作品（如同系列重制的新作）不是续作，从 1 编号
            let standalone = neighbors(&self.relations(id).await?, "前传").is_empty();
            return Ok(standalone.then_some(0));
        };
        let (mut current, mut child, mut offset) = (id, None, 0);
        let mut visited = HashSet::from([id]);
        for depth in 0..=MAX_HOPS {
            let relations = self.relations(current).await?;
            // 向上追溯到的前作须只有这一个续集，链才可信；条目自身有几个续作（剧场版、第二季等）与它的偏移无关
            if depth > 0 {
                let next = neighbors(&relations, "续集");
                if next.len() > 1 || child.is_some_and(|child| next.as_slice() != [child]) {
                    return Ok(None);
                }
            }
            // 只有 TV / WEB 正篇占集号：标成「前传」的剧场版、OVA 不算（Bangumi 上常见）；没标平台的照旧交给 full_tv 判断
            let mut seasons = Vec::new();
            for previous in neighbors(&relations, "前传") {
                let subject = self.subject(previous).await?;
                if subject.platform.as_deref().is_none_or(str::is_empty) || is_series_season(&subject) {
                    seasons.push((previous, subject));
                }
            }
            match seasons.as_slice() {
                [] => return Ok(Some(offset)),
                [(previous, subject)] if depth < MAX_HOPS && visited.insert(*previous) => {
                    let episodes = self.episode_pages(*previous, 1, 0).await?;
                    let Some((eps, start, end)) = full_tv(subject, &episodes) else {
                        return Ok(None);
                    };
                    if end >= today || end >= before || start >= before {
                        return Ok(None);
                    }
                    offset += eps;
                    before = start;
                    child = Some(current);
                    current = *previous;
                }
                _ => return Ok(None),
            }
        }
        Ok(None)
    }

    /// 番剧所在系列，返回（系列第一季条目，[`SeriesPlace`]，本条目是否算作一季）。季数为 0 表示衍生作品，放进系列的 `Specials`。
    ///
    /// - TV、WEB 正篇：沿唯一的「前传」追溯到第一季。前传是剧场版、OVA 等衍生作品时穿过它继续追溯
    ///   （衍生作品不计入季数）；前传不唯一、番名主体对不上、开播日期不早于后一部，
    ///   或本作是另起名字的独立作品（「龙珠超」之于「龙珠Z」，见 `independent_title`）时停止。
    ///   分割放送的后半段（「第2部分」、同写「第三季」的另一篇、「千年血战篇-诀别谭-」之于「千年血战篇」）与前一部同季，集号顺延，见 [`season_places`]。
    /// - 剧场版、OVA、OAD、SP、总集篇等：沿关联条目（前传、续集、番外篇等）找同系列的正篇，归入其系列；
    ///   优先关联层级最近的正篇，同一层有多个系列时取开播最早的；找不到时单独成目录（第 1 季）。
    pub async fn series_root(&self, id: i64) -> AppResult<SeriesRoot> {
        let me = self.subject(id).await?;
        let plain = |root: AnimeSummary, place: SeriesPlace, regular: bool| SeriesRoot {
            root,
            place,
            regular,
            film: None,
            folder: None,
        };
        if is_series_season(&me) {
            let (root, place) = self.season_chain(me).await?;
            return Ok(plain(root.summary(), place, true));
        }
        // 剧场版正片单独放在与 TV 同级的「<剧名> 剧场版/<片名> (<年份>)/」，媒体服务器按电影刮削
        // 多集的剧场版条目（几部合成一个条目）照旧按集放进 Specials，免得第 1 集与其余各集分在两处
        let eps = me.eps.filter(|e| *e > 0).or(me.total_episodes.filter(|e| *e > 0));
        let film = (is_film(&me) && eps.is_none_or(|e| e <= 1))
            .then(|| crate::library::series::film_name(display(&me), me.date.as_deref().or(me.air_date.as_deref())));
        let derivative = SeriesPlace { season: 0, offset: 0 };
        if let Some(root) = self.derivative_root(&me).await? {
            return Ok(SeriesRoot {
                film,
                ..plain(root.summary(), derivative, false)
            });
        }
        // 没有正篇：沿前传、续集连成一串的剧场版（GODZILLA 三部曲）共用一个剧名（各部番名的共同开头「哥斯拉」）；
        // 单独一部的剧场版用自己的番名。其他没有正篇的作品（单集 OVA 等）照旧放自己的 Season 01
        // 只对剧场版连串：动态漫画、网络短剧等不是剧场版的衍生作品照旧单独成目录
        let chain = if film.is_some() { self.film_chain(&me).await? } else { Vec::new() };
        let without = |n: &str| {
            let n = crate::library::series::without_film_word(n);
            if n.is_empty() { None } else { Some(n) }
        };
        if let (Some(first), true) = (chain.first(), chain.len() > 1) {
            let cn: Vec<&str> = chain.iter().map(display).collect();
            let original: Vec<&str> = chain.iter().map(|s| s.name.as_str()).filter(|n| !n.trim().is_empty()).collect();
            let base = crate::library::series::film_series_base(&cn)
                .or_else(|| without(cn[0]))
                .unwrap_or_else(|| cn[0].to_owned());
            let original_base = crate::library::series::film_series_base(&original).unwrap_or_else(|| base.clone());
            return Ok(SeriesRoot {
                film,
                folder: Some((original_base, base)),
                ..plain(first.summary(), derivative, false)
            });
        }
        let season = if film.is_some() { 0 } else { 1 };
        let folder = film.as_ref().map(|_| {
            let cn = without(display(&me)).unwrap_or_else(|| display(&me).to_owned());
            (without(&me.name).unwrap_or_else(|| cn.clone()), cn)
        });
        Ok(SeriesRoot {
            film,
            folder,
            ..plain(me.summary(), SeriesPlace { season, offset: 0 }, false)
        })
    }

    /// 没有正篇的衍生作品沿「前传」追到第一部、再沿「续集」往后，连成按上映顺序的一串（前传、续集唯一，开播先后一致，番名同系列）。
    /// 只有自己时是单独一部
    async fn film_chain(&self, me: &RawSubject) -> AppResult<Vec<RawSubject>> {
        const MAX_HOPS: usize = 10;
        let begin = |s: &RawSubject| date(s.date.as_deref().or(s.air_date.as_deref()));
        let names = [me.name.clone(), me.name_cn.clone()];
        let mut visited = HashSet::from([me.id]);
        // 已读过（有缓存）：再取一份放进结果
        let mut chain = std::collections::VecDeque::from([self.subject(me.id).await?]);
        for (label, back) in [("前传", true), ("续集", false)] {
            for _ in 0..MAX_HOPS {
                let cursor = if back { chain.front() } else { chain.back() }.expect("chain");
                let [next] = neighbors(&self.relations(cursor.id).await?, label)[..] else {
                    break;
                };
                let subject = self.subject(next).await?;
                let ordered = begin(&subject).zip(begin(cursor)).is_some_and(|(a, b)| if back { a < b } else { a > b });
                let related =
                    crate::subscription::matching::same_franchise(&[subject.name.as_str(), subject.name_cn.as_str()], &[names[0].as_str(), names[1].as_str()]);
                if is_series_season(&subject) || !ordered || !related || !visited.insert(subject.id) {
                    break;
                }
                if back {
                    chain.push_front(subject);
                } else {
                    chain.push_back(subject);
                }
            }
        }
        Ok(chain.into())
    }

    /// 从一季正篇沿「前传」追溯到第一季，返回第一季条目与起点在系列中的位置
    async fn season_chain(&self, start: RawSubject) -> AppResult<(RawSubject, SeriesPlace)> {
        const MAX_HOPS: usize = 30;
        let begin = |s: &RawSubject| date(s.date.as_deref().or(s.air_date.as_deref()));
        let mut visited = HashSet::from([start.id]);
        // cursor：正在追溯的条目（可能是途经的衍生作品）；chain：追到的各季正篇，从起点往前
        let mut cursor = start.id;
        let (mut cursor_names, mut cursor_date) = ([start.name.clone(), start.name_cn.clone()], begin(&start));
        let mut chain = vec![start];
        for _ in 0..MAX_HOPS {
            let mut previous = Vec::new();
            for p in neighbors(&self.relations(cursor).await?, "前传") {
                previous.push(self.subject(p).await?);
            }
            // 前传里除了上一季还有总集篇、特别编辑版（如「柱合会议」「Memories」）：不算上一季
            if previous.iter().filter(|s| is_series_season(s)).count() > 1 {
                previous.retain(|s| !is_series_season(s) || !is_recap(s));
            }
            let seasons = previous.iter().filter(|s| is_series_season(s)).count();
            let next = match (seasons, previous.len()) {
                (1, _) => previous.into_iter().find(is_series_season),
                (0, 1) => previous.pop(),
                _ => None,
            };
            let Some(next) = next else { break };
            let earlier = begin(&next).zip(cursor_date).is_some_and(|(a, b)| a < b);
            let names = [cursor_names[0].as_str(), cursor_names[1].as_str()];
            let related = crate::subscription::matching::same_franchise(&[next.name.as_str(), next.name_cn.as_str()], &names);
            // 另起名字的独立作品（龙珠 → 龙珠Z → 龙珠超）不是同一部的续季：停在这里，各自单独成目录
            let root = chain.last().expect("chain");
            let independent = is_series_season(&next)
                && crate::subscription::matching::independent_title(&[root.name.as_str(), root.name_cn.as_str()], &[next.name.as_str(), next.name_cn.as_str()]);
            if !earlier || !related || independent || !visited.insert(next.id) {
                break;
            }
            cursor = next.id;
            cursor_names = [next.name.clone(), next.name_cn.clone()];
            cursor_date = begin(&next);
            if is_series_season(&next) {
                chain.push(next);
            }
        }
        chain.reverse();
        let place = *season_places(&chain).last().expect("chain");
        Ok((chain.swap_remove(0), place))
    }

    /// 衍生作品所属系列的第一季：沿关联条目（最多穿过两层衍生作品）找与本作番名同系列的正篇，再追溯到第一季
    async fn derivative_root(&self, me: &RawSubject) -> AppResult<Option<RawSubject>> {
        const LINKS: &[&str] = &[
            "前传",
            "续集",
            "主线故事",
            "番外篇",
            "总集篇",
            "全集",
            "衍生",
            "不同演绎",
            "相同世界观",
            "角色出演",
        ];
        const MAX_SUBJECTS: usize = 16;
        let names = [me.name.as_str(), me.name_cn.as_str()];
        let mut visited = HashSet::from([me.id]);
        let mut queue = std::collections::VecDeque::from([(me.id, 0usize)]);
        let mut seasons = Vec::new();
        while let Some((id, depth)) = queue.pop_front() {
            for r in self.relations(id).await? {
                if r.kind != SUBJECT_TYPE_ANIME || !LINKS.contains(&r.relation.as_str()) || visited.len() >= MAX_SUBJECTS || !visited.insert(r.id) {
                    continue;
                }
                let subject = self.subject(r.id).await?;
                // 「不同演绎」只认直接指向的正篇（「魔法少女奈叶 The MOVIE 1st」之于 TV 版），不经它绕到别的衍生作品再往外找：
                // 「GODZILLA 怪獣惑星」→ 哥斯拉新作动画企划 → 1978 年的 TV 版不是同一个系列
                if r.relation == "不同演绎" && !is_series_season(&subject) {
                    continue;
                }
                // 关联类型说对方是本作的总集篇（「罗小黑战记 我选择的未来」之于 2019 年的剧场版）：总集篇不是正篇
                if r.relation == "总集篇" && is_series_season(&subject) {
                    continue;
                }
                // 只要求最终找到的正篇与本作番名同系列；途经的衍生作品（如前一部剧场版）副标题各不相同，不比番名
                if is_series_season(&subject) {
                    if crate::subscription::matching::same_franchise(&[subject.name.as_str(), subject.name_cn.as_str()], &names) {
                        seasons.push((depth, subject));
                    }
                } else if depth < 2 {
                    queue.push_back((subject.id, depth + 1));
                }
            }
        }
        // 优先直接关联的正篇（如「龙珠超 布罗利」→ 龙珠超），同一层有多个系列时取开播最早的
        let nearest = seasons.iter().map(|(d, _)| *d).min();
        let mut roots: Vec<RawSubject> = Vec::new();
        for (_, s) in seasons.into_iter().filter(|(d, _)| Some(*d) == nearest) {
            let (root, _) = self.season_chain(s).await?;
            if !roots.iter().any(|r| r.id == root.id) {
                roots.push(root);
            }
        }
        let begin = |s: &RawSubject| date(s.date.as_deref().or(s.air_date.as_deref()));
        Ok(roots.into_iter().min_by_key(|r| (begin(r).is_none(), begin(r), r.id)))
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// 按播出顺序给出的（原名，中文名，集数）算出各部的（季，偏移）
    fn places(chain: &[(&str, &str, i64)]) -> Vec<(u32, u32)> {
        let subjects: Vec<RawSubject> = chain
            .iter()
            .enumerate()
            .map(|(i, (name, name_cn, eps))| serde_json::from_value(json!({"id": i, "name": name, "name_cn": name_cn, "eps": eps, "platform": "TV"})).unwrap())
            .collect();
        season_places(&subjects).into_iter().map(|p| (p.season, p.offset)).collect()
    }

    #[test]
    fn split_cours_share_a_season() {
        // 同写「第N季」的几篇、写着「后半」的同季
        assert_eq!(
            places(&[
                ("Re:ゼロから始める異世界生活", "Re：从零开始的异世界生活", 25),
                ("Re:ゼロから始める異世界生活 2nd season", "Re：从零开始的异世界生活 第二季", 13),
                (
                    "Re:ゼロから始める異世界生活 2nd season 後半クール",
                    "Re：从零开始的异世界生活 第二季 后半部分",
                    12
                ),
                ("Re:ゼロから始める異世界生活 3rd season 襲擊編", "Re：从零开始的异世界生活 第三季 袭击篇", 8),
                ("Re:ゼロから始める異世界生活 3rd season 反擊編", "Re：从零开始的异世界生活 第三季 反击篇", 8),
                ("Re:ゼロから始める異世界生活 4th season 喪失編", "Re：从零开始的异世界生活 第四季 丧失篇", 11),
                ("Re:ゼロから始める異世界生活 4th season 奪還編", "Re：从零开始的异世界生活 第四季 夺还篇", 8),
            ]),
            [(1, 0), (2, 0), (2, 13), (3, 0), (3, 8), (4, 0), (4, 11)]
        );
        // 接在前一部篇章名后面的同季；接在第一季名后面的是新一季
        assert_eq!(
            places(&[
                ("BLEACH", "死神", 366),
                ("BLEACH 千年血戦篇", "死神 千年血战篇", 13),
                ("BLEACH 千年血戦篇-訣別譚-", "死神 千年血战篇-诀别谭-", 13),
                ("BLEACH 千年血戦篇-相剋譚-", "死神 千年血战篇-相克谭-", 14),
            ]),
            [(1, 0), (2, 0), (2, 13), (2, 26)]
        );
        // 「第2部分」「第2クール」与前一部同季
        assert_eq!(
            places(&[
                ("Dr.STONE", "石纪元", 24),
                ("Dr.STONE STONE WARS", "石纪元 石之战争", 11),
                ("Dr.STONE NEW WORLD", "石纪元 新世界", 11),
                ("Dr.STONE NEW WORLD 第2クール", "石纪元 新世界 第2部分", 11),
                ("Dr.STONE SCIENCE FUTURE", "石纪元 科学与未来", 12),
                ("Dr.STONE SCIENCE FUTURE 第2クール", "石纪元 科学与未来 第2部分", 12),
                ("Dr.STONE SCIENCE FUTURE 第3クール", "石纪元 科学与未来 第3部分", 13),
            ]),
            [(1, 0), (2, 0), (3, 0), (3, 11), (4, 0), (4, 12), (4, 24)]
        );
        // 「II」「III」紧贴番名是新一季；前一部集数未知时不能顺延编号，也算新一季
        assert_eq!(
            places(&[("オーバーロード", "", 13), ("オーバーロードII", "", 13), ("オーバーロードIII", "", 13)]),
            [(1, 0), (2, 0), (3, 0)]
        );
        assert_eq!(places(&[("Show", "秀", 12), ("Show 2", "秀", 12)]), [(1, 0), (2, 0)]);
        assert_eq!(
            places(&[("Show", "", 12), ("Show A", "", 0), ("Show A Part 2", "", 12)]),
            [(1, 0), (2, 0), (3, 0)]
        );
        // 写着分段的以分段为准：中文名把「第2クール」译成「第二季」「第二期」也不算新的一季
        assert_eq!(
            places(&[
                ("ハイキュー!! TO THE TOP", "排球少年 TO THE TOP", 13),
                ("ハイキュー!! TO THE TOP 第2クール", "排球少年 TO THE TOP 第二期", 12),
            ]),
            [(1, 0), (1, 13)]
        );
        assert_eq!(
            places(&[
                ("憂国のモリアーティ", "忧国的莫里亚蒂", 11),
                ("憂国のモリアーティ 2クール目", "忧国的莫里亚蒂 第二季", 13)
            ]),
            [(1, 0), (1, 11)]
        );
        // 前编/后编是同一季的两部分；只有日文名时也认得「シーズン」「Second Season」
        assert_eq!(
            places(&[
                ("呪術廻戦", "", 24),
                ("呪術廻戦 第2期", "", 23),
                ("呪術廻戦 死滅回游 前編", "", 12),
                ("呪術廻戦 死滅回游 後編", "", 12),
                ("呪術廻戦 Fourth Season", "", 12),
                ("呪術廻戦 シーズン5", "", 12),
            ]),
            [(1, 0), (2, 0), (3, 0), (3, 12), (4, 0), (5, 0)]
        );
    }

    #[test]
    fn infobox_aliases() {
        let raw: RawSubject = serde_json::from_str(
            r#"{"id":1,"name":"転生したら剣でした","name_cn":"转生就是剑","infobox":[
                {"key":"中文名","value":"转生就是剑"},
                {"key":"别名","value":[{"v":"轉生就是劍"},{"v":"TV"},{"v":"转生就是剑"},{"k":"罗马字","v":"Tensei Shitara Ken Deshita"},{"v":"轉生就是劍"}]},
                {"key":"别名","value":"转生成为魔剑"}]}"#,
        )
        .unwrap();
        assert_eq!(raw.aliases(), vec!["轉生就是劍", "Tensei Shitara Ken Deshita", "转生成为魔剑"]);
    }

    use sqlx::SqlitePool;

    pub(crate) async fn cache(db: &SqlitePool, path: &str, response: serde_json::Value) {
        sqlx::query("INSERT OR REPLACE INTO http_cache (key, body, fetched_at) VALUES (?, ?, ?)")
            .bind(format!("{API}{path}"))
            .bind(response.to_string())
            .bind(Utc::now().timestamp())
            .execute(db)
            .await
            .unwrap();
    }

    pub(crate) async fn subject(db: &SqlitePool, id: i64, name: &str, date: &str, eps: i64) {
        cache(
            db,
            &format!("/v0/subjects/{id}"),
            json!({"id": id, "name": name, "date": date, "eps": eps, "platform": "TV"}),
        )
        .await;
    }

    pub(crate) async fn chapters(db: &SqlitePool, id: i64, total: i64, offset: i64, date: &str) {
        let day = NaiveDate::parse_from_str(date, "%Y-%m-%d").unwrap();
        let data: Vec<_> = (1..=total)
            .map(|e| {
                json!({"id": id * 100 + e, "sort": e + offset,
            "ep": e, "type": 0, "airdate": (day + chrono::Duration::weeks(e - 1)).to_string()})
            })
            .collect();
        cache(
            db,
            &format!("/v0/episodes?subject_id={id}&type=0&limit=200&offset=0"),
            json!({"data": data, "total": total, "offset": 0}),
        )
        .await;
    }

    #[test]
    fn decodes_supported_entities_once_and_preserves_other_text() {
        assert_eq!(
            decode_html_entities("&amp;&lt;&gt;&quot;&apos;&nbsp;&#39;&#x4E2D;&#X1F600;"),
            "&<>\"'\u{a0}'中😀"
        );
        assert_eq!(
            decode_html_entities("甲 & 乙; &unknown; &#0; &#xD800; &#1114112; &#xZ; &amp; &amp;amp; &lt"),
            "甲 & 乙; &unknown; &#0; &#xD800; &#1114112; &#xZ; & &amp; &lt"
        );
    }

    #[tokio::test]
    async fn decodes_bangumi_detail_and_matches_release_title() {
        use crate::subscription::matching::{TitleMatch, title_matches};

        let tmp = tempfile::tempdir().unwrap();
        let db = crate::database::connect(&tmp.path().join("test.db")).await.unwrap();
        let bangumi = Bangumi::new(Arc::new(Http::new(&Default::default(), db.clone()).unwrap()));
        cache(
            &db,
            "/v0/subjects/1",
            json!({"id": 1, "name": "A &amp; B", "name_cn": "甲 &#38; 乙", "summary": "&quot;简介&quot;&#13;&#10;&lt;内容&gt;"}),
        )
        .await;
        cache(
            &db,
            "/v0/episodes?subject_id=1&type=0&limit=200&offset=0",
            json!({"data": [{"id": 1, "sort": 1, "name": "A&#39;s Story", "name_cn": "甲 &amp; 乙"}], "total": 1, "offset": 0}),
        )
        .await;

        let detail = bangumi.detail(1).await.unwrap();
        assert_eq!(detail.base.name, "A & B");
        assert_eq!(detail.base.name_cn, "甲 & 乙");
        assert_eq!(detail.summary, "\"简介\"\n<内容>");
        assert_eq!(detail.episodes[0].name, "A's Story");
        assert_eq!(detail.episodes[0].name_cn, "甲 & 乙");
        let names = [detail.base.name.as_str(), detail.base.name_cn.as_str()];
        assert_eq!(title_matches("A & B", &names), TitleMatch::Exact);
        assert_eq!(title_matches("甲 & 乙", &names), TitleMatch::Exact);
        assert_eq!(title_matches("A & B Season 2", &names), TitleMatch::No);
    }

    #[test]
    fn special_markers_match_whole_words() {
        let tv = |name: &str| serde_json::from_value::<RawSubject>(json!({"id": 1, "name": name, "platform": "TV"})).unwrap();
        assert!(is_regular_tv(&tv("弱虫ペダル GRANDE ROAD")));
        assert!(is_regular_tv(&tv("兽装机攻断空我NOVA")));
        assert!(!is_regular_tv(&tv("Show OVA")));
        assert!(!is_regular_tv(&tv("Show 総集編")));
        // 少数人打的「剧场版」标签不能推翻 TV 正篇（龙珠超 比鲁斯：TV 66 票、剧场版 7 票）
        let tagged = |tags: serde_json::Value| {
            serde_json::from_value::<RawSubject>(json!({"id": 1, "name": "ドラゴンボール超 ビルス", "platform": "TV", "tags": tags})).unwrap()
        };
        assert!(is_regular_tv(&tagged(
            json!([{"name": "2026年10月", "count": 93}, {"name": "TV", "count": 66}, {"name": "剧场版", "count": 7}])
        )));
        assert!(!is_regular_tv(&tagged(json!([{"name": "总集篇", "count": 40}, {"name": "TV", "count": 66}]))));
        assert!(!is_regular_tv(&tagged(json!([{"name": "剧场版"}]))));
    }

    #[tokio::test]
    async fn predecessor_chain_requires_complete_consistent_tv_seasons() {
        let tmp = tempfile::tempdir().unwrap();
        let db = crate::database::connect(&tmp.path().join("test.db")).await.unwrap();
        let bangumi = Bangumi::new(Arc::new(Http::new(&Default::default(), db.clone()).unwrap()));
        for (id, eps, day) in [
            (207195, 12, "2018-01-04"),
            (262897, 13, "2021-01-07"),
            (405785, 12, "2024-04-04"),
            (1424, 14, "2009-04-02"),
            (3774, 26, "2010-04-06"),
        ] {
            subject(&db, id, "TV series", day, eps).await;
            chapters(&db, id, if id == 1424 { 13 } else { eps }, 0, day).await;
        }
        for (id, previous, next) in [
            (207195, 0, 262897),
            (262897, 207195, 405785),
            (405785, 262897, 0),
            (1424, 0, 3774),
            (3774, 1424, 0),
        ] {
            let mut relations = vec![json!({"id":1, "type":2, "relation":"番外篇"})];
            if previous != 0 {
                relations.push(json!({"id":previous, "type":2, "relation":"前传"}));
            }
            if next != 0 {
                relations.push(json!({"id":next, "type":2, "relation":"续集"}));
            }
            cache(&db, &format!("/v0/subjects/{id}/subjects"), json!(relations)).await;
        }
        assert_eq!(bangumi.chain_offset(262897).await.unwrap(), Some(12));
        assert_eq!(bangumi.chain_offset(405785).await.unwrap(), Some(25));
        assert_eq!(bangumi.chain_offset(3774).await.unwrap(), None);
        // 首季有多个续作（第二季、剧场版）也没有前传：偏移为 0
        cache(
            &db,
            "/v0/subjects/207195/subjects",
            json!([{"id":262897,"type":2,"relation":"续集"}, {"id":999,"type":2,"relation":"续集"}]),
        )
        .await;
        assert_eq!(bangumi.chain_offset(207195).await.unwrap(), Some(0));
        // 标成「前传」的剧场版不占 TV 集号，推算时跳过
        cache(
            &db,
            "/v0/subjects/888",
            json!({"id": 888, "name": "Movie", "date": "2025-06-01", "eps": 1, "platform": "剧场版"}),
        )
        .await;
        cache(
            &db,
            "/v0/subjects/207195/subjects",
            json!([{"id":262897,"type":2,"relation":"续集"}, {"id":888,"type":2,"relation":"前传"}]),
        )
        .await;
        assert_eq!(bangumi.chain_offset(207195).await.unwrap(), Some(0));
        assert_eq!(bangumi.chain_offset(262897).await.unwrap(), Some(12));
        // 没标平台的前传不能直接跳过，交给 full_tv 判断（判不了就推不出）
        cache(&db, "/v0/subjects/777", json!({"id": 777, "name": "Old", "date": "2015-01-01", "eps": 12})).await;
        chapters(&db, 777, 12, 0, "2015-01-01").await;
        cache(
            &db,
            "/v0/subjects/207195/subjects",
            json!([{"id":262897,"type":2,"relation":"续集"}, {"id":777,"type":2,"relation":"前传"}]),
        )
        .await;
        assert_eq!(bangumi.chain_offset(207195).await.unwrap(), None);

        cache(
            &db,
            "/v0/subjects/207195/subjects",
            json!([{"id":262897,"type":2,"relation":"续集"}, {"id":405785,"type":2,"relation":"续集"}]),
        )
        .await;
        assert_eq!(bangumi.chain_offset(262897).await.unwrap(), None);
        cache(
            &db,
            "/v0/subjects/207195/subjects",
            json!([{"id":262897,"type":2,"relation":"续集"}, {"id":405785,"type":2,"relation":"前传"}]),
        )
        .await;
        assert_eq!(bangumi.chain_offset(405785).await.unwrap(), None);
        cache(
            &db,
            "/v0/episodes?subject_id=207195&type=0&limit=200&offset=0",
            json!({"total":12,"offset":0,"data":[]}),
        )
        .await;
        assert!(bangumi.chain_offset(262897).await.is_err());

        // 被判成特别篇的条目：没有前传时不是续作，偏移为 0；有前传则推不出
        cache(
            &db,
            "/v0/subjects/555",
            json!({"id": 555, "name": "Show 総集編", "date": "2026-10-11", "eps": 12, "platform": "TV"}),
        )
        .await;
        cache(&db, "/v0/subjects/555/subjects", json!([{"id":132220,"type":2,"relation":"不同演绎"}])).await;
        assert_eq!(bangumi.chain_offset(555).await.unwrap(), Some(0));
        cache(&db, "/v0/subjects/555/subjects", json!([{"id":207195,"type":2,"relation":"前传"}])).await;
        assert_eq!(bangumi.chain_offset(555).await.unwrap(), None);
    }

    #[test]
    fn maps_calendar_subject() {
        let raw: RawSubject = serde_json::from_str(
            r#"{"id":390200,"name":"列女战纪","name_cn":"列女战纪：女娲石记","summary":"","air_date":"2026-10-05","air_weekday":1,
            "rating":{"total":9,"score":3.9},"images":{"large":"http://lain.bgm.tv/pic/cover/l/x.jpg","common":"http://lain.bgm.tv/pic/cover/c/x.jpg"},"collection":{"doing":6}}"#,
        )
        .expect("parse");
        let s = raw.summary();
        assert_eq!(s.cover.as_deref(), Some("https://lain.bgm.tv/r/400/pic/cover/l/x.jpg"));
        assert_eq!(s.air_weekday, Some(1));
        assert_eq!(s.popularity, 6);
        assert_eq!(s.rank, None);
    }

    #[test]
    fn maps_v0_subject_and_derives_weekday() {
        let raw: RawSubject = serde_json::from_str(
            r#"{"date":"2026-10-03","platform":"TV","images":{"large":"https://lain.bgm.tv/pic/cover/l/17/c7/554779_oPitO.jpg"},"name":"生徒会","name_cn":"学生会也有洞！",
            "rating":{"rank":404,"score":7.8},"collection":{"doing":20027,"wish":4316},"id":554779,"eps":12,"tags":[{"name":"喜剧","count":1}]}"#,
        )
        .expect("parse");
        let s = raw.summary();
        assert_eq!(s.air_weekday, Some(6), "2026-10-03 is Saturday");
        assert_eq!(s.eps, Some(12));
        assert_eq!(s.popularity, 20027 + 4316 / 4);
        assert_eq!(s.display_name(), "学生会也有洞！");
        assert_eq!(s.cover.as_deref(), Some("https://lain.bgm.tv/r/400/pic/cover/l/17/c7/554779_oPitO.jpg"));
    }

    #[test]
    fn normalizes_summary() {
        assert_eq!(normalize_text("a\r\n\r\n\r\n\r\nb\r\nc  \n"), "a\n\nb\nc");
    }

    #[test]
    fn previous_seasons_wrap_across_years() {
        let (year, season) = current_season();
        let prev = previous_seasons(4);
        assert_eq!(prev.len(), 4);
        assert_eq!(prev[3], (year - 1, season));
        assert!(prev.windows(2).all(|w| w[0] > w[1]) && prev[0] < (year, season));
    }

    #[tokio::test]
    async fn calendar_adds_earlier_shows_still_airing_from_cached_seasons() {
        let tmp = tempfile::tempdir().unwrap();
        let db = crate::database::connect(&tmp.path().join("test.db")).await.unwrap();
        let bangumi = Bangumi::new(Arc::new(Http::new(&Default::default(), db.clone()).unwrap()));
        let today = chrono::Local::now().date_naive();
        let ago = |weeks: i64| (today - chrono::Duration::weeks(weeks)).to_string();
        let days: Vec<_> = (1..=7)
            .map(|id| json!({"weekday": {"id": id}, "items": if id == 1 { json!([{"id": 1, "name": "本季新番", "air_date": today.to_string()}]) } else { json!([]) }}))
            .collect();
        cache(&db, "/calendar", json!(days)).await;
        // 上一季：一部还在播的年番、一部已完结的番、一部集数未知的番，以及已在放送表中的番
        let (year, season) = previous_seasons(1)[0];
        let first = season_start_month(season).unwrap();
        let list = json!({"data": [
            {"id": 2, "name": "年番", "date": ago(20), "eps": 48, "collection": {"doing": 10}},
            {"id": 3, "name": "已完结", "date": ago(20), "eps": 12},
            {"id": 4, "name": "集数未知", "date": ago(20)},
            {"id": 1, "name": "本季新番", "date": ago(20), "eps": 48}
        ], "total": 4, "offset": 0});
        cache(
            &db,
            &format!("/v0/subjects?type=2&cat=1&year={year}&month={first}&sort=date&limit=50&offset=0"),
            list,
        )
        .await;
        for month in first + 1..first + 3 {
            cache(
                &db,
                &format!("/v0/subjects?type=2&cat=1&year={year}&month={month}&sort=date&limit=50&offset=0"),
                json!({"data": [], "total": 0, "offset": 0}),
            )
            .await;
        }

        let cal = bangumi.calendar(Fetch::Cached).await.unwrap().data;
        let ids: Vec<i64> = cal.iter().flat_map(|d| d.items.iter().map(|a| a.id)).collect();
        assert_eq!(ids.iter().filter(|id| **id == 1).count(), 1);
        assert!(ids.contains(&2) && !ids.contains(&3) && !ids.contains(&4));
        let weekday = weekday_of(&ago(20)).unwrap();
        assert!(cal.iter().find(|d| d.weekday == weekday).unwrap().items.iter().any(|a| a.id == 2));
    }

    #[test]
    fn low_vote_tags_do_not_make_a_special() {
        let subject = |tags: serde_json::Value| -> RawSubject {
            serde_json::from_value(json!({"id": 1, "name": "仙逆 年番3", "platform": "WEB", "eps": 52, "tags": tags})).unwrap()
        };
        // 一两个人误打的「剧场版」不算；多人打的、没有人数的（旧缓存）照常算
        assert!(is_series_season(&subject(
            json!([{"name": "国产", "count": 39}, {"name": "剧场版", "count": 1}])
        )));
        assert!(!is_series_season(&subject(json!([{"name": "剧场版", "count": 30}]))));
        assert!(!is_series_season(&subject(json!([{"name": "剧场版"}]))));
    }

    #[tokio::test]
    async fn search_hides_web_entries_unless_enabled() {
        let tmp = tempfile::tempdir().unwrap();
        let db = crate::database::connect(&tmp.path().join("test.db")).await.unwrap();
        let bangumi = Bangumi::new(Arc::new(Http::new(&Default::default(), db.clone()).unwrap()));
        let body = json!({ "keyword": "仙逆", "sort": "match", "filter": { "type": [SUBJECT_TYPE_ANIME], "nsfw": false } });
        // 原始结果 3 页：第 1 页全是 WEB，第 2 页有一部 TV，第 3 页又一部 TV
        let item = |id: i64, platform: &str| json!({"id": id, "name": format!("仙逆{id}"), "platform": platform});
        let pages = [
            (0, vec![item(1, "WEB"), item(2, "WEB")]),
            (2, vec![item(3, "TV"), item(4, "WEB")]),
            (4, vec![item(5, "TV")]),
        ];
        for (offset, data) in &pages {
            let path = format!("/v0/search/subjects?limit=30&offset={offset}");
            sqlx::query("INSERT INTO http_cache (key, body, fetched_at) VALUES (?, ?, ?)")
                .bind(format!("{API}{path}#{body}"))
                .bind(json!({"data": data, "total": 5, "offset": offset}).to_string())
                .bind(Utc::now().timestamp())
                .execute(&db)
                .await
                .unwrap();
        }
        let ids = |p: &Page<AnimeSummary>| p.items.iter().map(|a| a.id).collect::<Vec<_>>();
        // 隐藏 WEB：第 1 页为空时接着取，凑出 TV 条目；下一页从原始位置 4 接着取，不重复
        let first = bangumi.search("仙逆", 0, false).await.unwrap();
        assert_eq!((ids(&first), first.next_offset), (vec![3], Some(4)));
        let second = bangumi.search("仙逆", 4, false).await.unwrap();
        assert_eq!((ids(&second), second.next_offset), (vec![5], None));
        // 显示 WEB：照原样一页
        let all = bangumi.search("仙逆", 0, true).await.unwrap();
        assert_eq!((ids(&all), all.next_offset), (vec![1, 2], Some(2)));
    }

    #[test]
    fn calendar_items_take_type_and_eps_from_lists() {
        let item = |id, platform: Option<&str>, eps| AnimeSummary {
            id,
            name: String::new(),
            name_cn: String::new(),
            cover: None,
            air_date: None,
            air_weekday: Some(1),
            score: None,
            rank: None,
            eps,
            platform: platform.map(Into::into),
            popularity: 0,
            airing: None,
        };
        let mut days = vec![CalendarDay {
            weekday: 1,
            items: vec![item(1, None, None), item(2, None, None), item(3, None, Some(12))],
        }];
        let known: HashMap<_, _> = [item(1, Some("WEB"), None), item(3, Some("TV"), Some(24))]
            .into_iter()
            .map(|a| (a.id, a))
            .collect();
        fill_from_lists(&mut days, &known);
        let got: Vec<_> = days[0].items.iter().map(|a| (a.platform.as_deref(), a.eps)).collect();
        // 放送表已有的集数不被覆盖；列表里没有的条目保持未知
        assert_eq!(got, vec![(Some("WEB"), None), (None, None), (Some("TV"), Some(12))]);
    }

    #[test]
    fn manual_update_uses_short_min_age() {
        assert_eq!(Fetch::Force.ttl(LIST_TTL), FORCE_MIN_AGE);
        assert_eq!(Fetch::Refresh.ttl(LIST_TTL), LIST_TTL);
        assert_eq!(Fetch::Force.ttl(Duration::from_secs(60)), Duration::from_secs(60));
    }

    #[tokio::test]
    async fn progress_is_reported_during_fetch_and_cleared_after() {
        let tmp = tempfile::tempdir().unwrap();
        let db = crate::database::connect(&tmp.path().join("test.db")).await.unwrap();
        let bangumi = Bangumi::new(Arc::new(Http::new(&Default::default(), db.clone()).unwrap()));
        let key = season_progress_key(2025, 1);
        // 并发获取同一列表：先结束的一方不撤下仍在进行的那一方的进度
        let a = bangumi.track(key.clone());
        let b = bangumi.track(key.clone());
        let p = ListProgress {
            done: 1,
            total: 3,
            items: 50,
            ..Default::default()
        };
        b.set(p.clone());
        drop(a);
        assert_eq!(bangumi.progress(&key), Some(p));
        drop(b);
        assert_eq!(bangumi.progress(&key), None);

        let page = json!({"data": [{"id": 1, "name": "A"}], "total": 1, "offset": 0});
        for month in 1..=3 {
            cache(
                &db,
                &format!("/v0/subjects?type=2&cat=1&year=2025&month={month}&sort=date&limit=50&offset=0"),
                page.clone(),
            )
            .await;
        }
        assert_eq!(bangumi.season(2025, 1, Fetch::Cached).await.unwrap().data.len(), 1);
        assert_eq!(bangumi.progress(&key), None);
    }

    #[tokio::test]
    async fn season_progress_carries_partial_list_while_fetching() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let tmp = tempfile::tempdir().unwrap();
        let db = crate::database::connect(&tmp.path().join("test.db")).await.unwrap();
        let mut bangumi = Bangumi::new(Arc::new(Http::new(&Default::default(), db).unwrap()));
        // 每页慢 300 毫秒返回：第一个月取完时还在取后两个月
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        bangumi.official_api = format!("http://{}", listener.local_addr().unwrap());
        tokio::spawn(async move {
            let mut n = 0;
            while let Ok((mut sock, _)) = listener.accept().await {
                n += 1;
                let body = format!(r#"{{"data":[{{"id":{n},"name":"A{n}"}}],"total":1,"offset":0}}"#);
                tokio::spawn(async move {
                    let mut buf = vec![0u8; 4096];
                    let _ = sock.read(&mut buf).await;
                    tokio::time::sleep(Duration::from_millis(300)).await;
                    let resp = format!(
                        "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
                        body.len()
                    );
                    let _ = sock.write_all(resp.as_bytes()).await;
                });
            }
        });
        let key = season_progress_key(2025, 2);
        let poll = async {
            loop {
                tokio::time::sleep(Duration::from_millis(50)).await;
                if let Some(p) = bangumi.progress(&key).filter(|p| p.done >= 1) {
                    return p;
                }
            }
        };
        let (list, seen) = tokio::join!(bangumi.season(2025, 2, Fetch::Cached), poll);
        assert_eq!(list.unwrap().data.len(), 3);
        assert!(seen.done < 3, "取完前就拿到了部分结果");
        assert_eq!(seen.preview.len(), seen.items as usize);
        assert!(!seen.preview.is_empty());
    }

    #[test]
    fn airing_estimate_allows_breaks() {
        let today = NaiveDate::from_ymd_opt(2026, 12, 4).unwrap();
        let show = |date: &str, eps| AnimeSummary {
            id: 1,
            name: String::new(),
            name_cn: String::new(),
            cover: None,
            air_date: Some(date.into()),
            air_weekday: None,
            score: None,
            rank: None,
            eps,
            platform: None,
            popularity: 0,
            airing: None,
        };
        // 51 集、2 月开播：12 月仍在播
        assert!(still_airing(&show("2026-02-01", Some(51)), today));
        // 24 集、7 月开播：最后一集 12 月中旬
        assert!(still_airing(&show("2026-07-03", Some(24)), today));
        // 24 集、4 月开播：9 月已完结，超过宽限期
        assert!(!still_airing(&show("2026-04-12", Some(24)), today));
        // 最后一集刚过两周，仍在宽限期内（可能停播过）
        assert!(still_airing(&show("2026-07-10", Some(20)), today));
        assert!(!still_airing(&show("2026-12-10", Some(12)), today));
        assert!(!still_airing(&show("2026-07-03", None), today));
        // 已知完结时刻：完结后立即不算在播，不等宽限期
        let mut ended = show("2026-07-03", Some(24));
        ended.airing = Some(crate::providers::bangumi_data::Airing {
            start: 0,
            weekly: false,
            end: Some(chrono::DateTime::parse_from_rfc3339("2026-12-01T15:00:00Z").unwrap().timestamp()),
        });
        assert!(!still_airing(&ended, today));
        ended.airing.as_mut().unwrap().end = Some(chrono::DateTime::parse_from_rfc3339("2026-12-04T15:00:00Z").unwrap().timestamp());
        assert!(still_airing(&ended, today), "完结当天仍算");
    }

    #[test]
    fn season_months() {
        assert_eq!(season_start_month(4), Some(10));
        assert_eq!(season_start_month(0), None);
    }

    #[test]
    fn mirror_body_uses_official_image_host() {
        let body = r#"{"images":{"large":"https://lain.bgm.lat/pic/cover/l/x.jpg","small":"http://lain.bgm.lat/r/200/pic/cover/l/x.jpg"}}"#.to_owned();
        let out = canonical_body(body, Some("https://lain.bgm.lat"));
        assert_eq!(
            out,
            r#"{"images":{"large":"https://lain.bgm.tv/pic/cover/l/x.jpg","small":"http://lain.bgm.tv/r/200/pic/cover/l/x.jpg"}}"#
        );
        assert_eq!(canonical_body("a".into(), None), "a");
    }

    /// 只回一份固定内容、记下请求路径的本机 HTTP 服务
    async fn stub_server(body: &'static str) -> (String, Arc<StdMutex<Vec<String>>>) {
        stub_server_with("200 OK", body).await
    }

    async fn stub_server_with(status: &'static str, body: &'static str) -> (String, Arc<StdMutex<Vec<String>>>) {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let seen = Arc::new(StdMutex::new(Vec::new()));
        let log = seen.clone();
        tokio::spawn(async move {
            while let Ok((mut sock, _)) = listener.accept().await {
                let mut buf = vec![0u8; 8192];
                let n = sock.read(&mut buf).await.unwrap_or(0);
                let req = String::from_utf8_lossy(&buf[..n]).into_owned();
                log.lock().unwrap().push(req.split_whitespace().nth(1).unwrap_or_default().to_owned());
                let resp = format!(
                    "HTTP/1.1 {status}\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = sock.write_all(resp.as_bytes()).await;
            }
        });
        (format!("http://{addr}"), seen)
    }

    #[test]
    fn p1_search_results_take_v0_shape() {
        let p1 = json!({"total": 2, "data": [
            {"id": 2567, "name": "生徒会の一存", "nameCN": "学生会的一己之见", "type": 2,
             "info": "12话 / 2009年10月2日 / 佐藤卓哉", "rating": {"rank": 1170, "score": 7.39, "count": [1, 2]},
             "platform": {"id": 1, "type": "TV", "typeCN": "TV"},
             "images": {"large": "https://lain.bgm.tv/pic/cover/l/dd/a0/2567_090zo.jpg"}},
            {"id": 458994, "name": "x", "nameCN": "", "info": "*", "platform": {"type": "web", "typeCN": "WEB"}}
        ]});
        let text = p1_search_to_v0(&p1.to_string(), 30).unwrap();
        let page: RawPage<RawSubject> = serde_json::from_str(&text).unwrap();
        assert_eq!((page.total, page.offset), (2, 30));
        let a = page.data[0].summary();
        assert_eq!(
            (a.id, a.name_cn.as_str(), a.air_date.as_deref(), a.eps),
            (2567, "学生会的一己之见", Some("2009-10-02"), Some(12))
        );
        assert_eq!((a.platform.as_deref(), a.score, a.rank), (Some("TV"), Some(7.39), Some(1170)));
        assert!(a.cover.is_some());
        let b = page.data[1].summary();
        assert_eq!((b.platform.as_deref(), b.air_date, b.eps), (Some("WEB"), None, None));
    }

    /// 接受连接但永不回应：模拟官方 v0 故障时挂起、或被墙时连接无回应
    async fn hang_server() -> (String, Arc<StdMutex<Vec<String>>>) {
        use tokio::io::AsyncReadExt;
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let seen = Arc::new(StdMutex::new(Vec::new()));
        let log = seen.clone();
        tokio::spawn(async move {
            while let Ok((mut sock, _)) = listener.accept().await {
                let log = log.clone();
                tokio::spawn(async move {
                    let mut buf = vec![0u8; 8192];
                    let n = sock.read(&mut buf).await.unwrap_or(0);
                    let req = String::from_utf8_lossy(&buf[..n]).into_owned();
                    log.lock().unwrap().push(req.split_whitespace().nth(1).unwrap_or_default().to_owned());
                    tokio::time::sleep(Duration::from_secs(60)).await;
                    drop(sock);
                });
            }
        });
        (format!("http://{addr}"), seen)
    }

    const P1_HIT: &str =
        r#"{"total":1,"data":[{"id":2567,"name":"生徒会の一存","nameCN":"学生会的一己之见","info":"12话 / 2009年10月2日","platform":{"typeCN":"TV"}}]}"#;
    const V0_HIT: &str = r#"{"total":1,"offset":0,"data":[{"id":7,"name":"v0","platform":"TV"}]}"#;
    /// 测试用的分段超时：对冲间隔要明显长于全局节流（相邻请求至少间隔 300 毫秒）
    const FAST: SearchTiming = SearchTiming {
        hedge: Duration::from_millis(800),
        total: Duration::from_millis(3000),
        retry_after: Duration::from_secs(600),
    };

    async fn search_bangumi(mirror: Option<String>) -> (Bangumi, tempfile::TempDir) {
        let tmp = tempfile::tempdir().unwrap();
        let db = crate::database::connect(&tmp.path().join("test.db")).await.unwrap();
        let network = match mirror {
            Some(m) => crate::config::NetworkSettings {
                bangumi_mirror: crate::config::BangumiMirror::Custom,
                bangumi_api_url: m,
                ..Default::default()
            },
            None => Default::default(),
        };
        let mut bangumi = Bangumi::new(Arc::new(Http::new(&network, db).unwrap()));
        bangumi.search_timing = FAST;
        (bangumi, tmp)
    }

    fn ids(p: &Page<AnimeSummary>) -> Vec<i64> {
        p.items.iter().map(|a| a.id).collect()
    }

    #[tokio::test]
    async fn search_falls_back_to_p1_when_v0_search_fails() {
        let (mut bangumi, _tmp) = search_bangumi(None).await;
        let (v0, v0_seen) = stub_server_with("500 Internal Server Error", r#"{"title":"Internal Server Error"}"#).await;
        let (next, next_seen) = stub_server(P1_HIT).await;
        bangumi.official_api = v0;
        bangumi.official_next = next;

        // v0 失败立即改走 p1，不等对冲间隔
        let started = Instant::now();
        let page = bangumi.search("学生会", 0, false).await.unwrap();
        assert!(started.elapsed() < FAST.hedge, "{:?}", started.elapsed());
        assert_eq!(ids(&page), [2567]);
        assert_eq!(page.items[0].air_date.as_deref(), Some("2009-10-02"));
        assert_eq!(next_seen.lock().unwrap().as_slice(), ["/p1/search/subjects?limit=30&offset=0"]);
        assert_eq!(v0_seen.lock().unwrap().len(), 1);

        // v0 失败过：之后先走 p1，v0 不再被请求
        bangumi.search("会长", 0, false).await.unwrap();
        assert_eq!(v0_seen.lock().unwrap().len(), 1);
        assert_eq!(next_seen.lock().unwrap().len(), 2);
    }

    #[tokio::test]
    async fn slow_official_is_overtaken_by_mirror_and_moved_back() {
        // 官方 v0 挂起（故障或被墙）：对冲间隔后并行启动备用源，备用源先返回即结束
        let (mirror, mirror_seen) = stub_server(V0_HIT).await;
        let (mut bangumi, _tmp) = search_bangumi(Some(mirror)).await;
        let (v0, v0_seen) = hang_server().await;
        let (next, next_seen) = stub_server(P1_HIT).await;
        bangumi.official_api = v0;
        bangumi.official_next = next;

        let started = Instant::now();
        let page = bangumi.search("学生会", 0, false).await.unwrap();
        let took = started.elapsed();
        assert!(took >= FAST.hedge && took < FAST.hedge * 3, "{took:?}");
        assert_eq!(ids(&page), [7]);
        assert!(next_seen.lock().unwrap().is_empty());

        // 被反超的官方 v0 排到后面：下一次直接走备用源，不再等对冲间隔
        let started = Instant::now();
        bangumi.search("会长", 0, false).await.unwrap();
        assert!(started.elapsed() < FAST.hedge, "{:?}", started.elapsed());
        assert_eq!(mirror_seen.lock().unwrap().len(), 2);
        assert_eq!(v0_seen.lock().unwrap().len(), 1);
    }

    #[tokio::test]
    async fn broken_mirror_and_v0_fall_through_to_p1_without_sending_p1_to_mirror() {
        // 备用源以 200 返回 404 内容（bgm.lat、anibt 的 /p1 即如此）：不算有效结果
        let (mirror, mirror_seen) = stub_server(r#"{"code":404,"error":"Not Found"}"#).await;
        let (mut bangumi, _tmp) = search_bangumi(Some(mirror)).await;
        let (v0, _) = stub_server_with("500 Internal Server Error", "{}").await;
        let (next, _) = stub_server(P1_HIT).await;
        bangumi.official_api = v0;
        bangumi.official_next = next;

        assert_eq!(ids(&bangumi.search("学生会", 0, false).await.unwrap()), [2567]);
        assert!(mirror_seen.lock().unwrap().iter().all(|p| p.starts_with("/v0/")));
    }

    #[tokio::test]
    async fn all_sources_failing_reports_search_down() {
        let (mirror, _) = stub_server_with("502 Bad Gateway", r#"{"code":502}"#).await;
        let (mut bangumi, _tmp) = search_bangumi(Some(mirror)).await;
        let (v0, _) = stub_server_with("500 Internal Server Error", "{}").await;
        let (next, next_seen) = stub_server_with("502 Bad Gateway", "{}").await;
        bangumi.official_api = v0;
        bangumi.official_next = next;

        let err = bangumi.search("学生会", 0, false).await.unwrap_err();
        assert!(matches!(err, AppError::Localized { key: "bangumiSearchDown", .. }), "{err}");
        assert_eq!(next_seen.lock().unwrap().len(), 1);
    }

    #[tokio::test]
    async fn all_sources_hanging_stop_at_total_timeout() {
        let (mirror, _) = hang_server().await;
        let (mut bangumi, _tmp) = search_bangumi(Some(mirror)).await;
        let (v0, _) = hang_server().await;
        let (next, next_seen) = hang_server().await;
        bangumi.official_api = v0;
        bangumi.official_next = next;

        let started = Instant::now();
        let err = bangumi.search("学生会", 0, false).await.unwrap_err();
        let took = started.elapsed();
        assert!(took >= FAST.total && took < FAST.total * 2, "{took:?}");
        assert!(matches!(err, AppError::Localized { key: "bangumiSearchDown", .. }), "{err}");
        // 三个来源都按对冲间隔启动过
        assert_eq!(next_seen.lock().unwrap().len(), 1);
    }

    #[tokio::test]
    async fn search_without_mirror_reports_unreachable_when_official_is_down() {
        let (mut bangumi, _tmp) = search_bangumi(None).await;
        // 端口 1 无服务：官方连不上
        bangumi.official_api = "http://127.0.0.1:1".into();
        bangumi.official_next = "http://127.0.0.1:1".into();
        let err = bangumi.search("学生会", 0, false).await.unwrap_err();
        assert!(matches!(err, AppError::Localized { key: "bangumiUnreachable", .. }), "{err}");
        assert!(bangumi.official_down());
    }

    #[tokio::test]
    async fn failed_source_is_probed_again_after_retry_window() {
        let (mut bangumi, _tmp) = search_bangumi(None).await;
        bangumi.search_timing.retry_after = Duration::from_millis(1500);
        let (v0, v0_seen) = stub_server_with("500 Internal Server Error", "{}").await;
        let (next, _) = stub_server(P1_HIT).await;
        bangumi.official_api = v0;
        bangumi.official_next = next;

        bangumi.search("学生会", 0, false).await.unwrap();
        bangumi.search("会长", 0, false).await.unwrap();
        assert_eq!(v0_seen.lock().unwrap().len(), 1);
        // 过了恢复窗口：官方 v0 重新排在最前，再探测一次
        tokio::time::sleep(Duration::from_millis(1600)).await;
        bangumi.search("副会长", 0, false).await.unwrap();
        assert_eq!(v0_seen.lock().unwrap().len(), 2);
    }

    #[tokio::test]
    #[ignore = "需要联网"]
    async fn live_search_returns_results() {
        let tmp = tempfile::tempdir().unwrap();
        let db = crate::database::connect(&tmp.path().join("test.db")).await.unwrap();
        let bangumi = Bangumi::new(Arc::new(Http::new(&Default::default(), db).unwrap()));
        let started = Instant::now();
        let page = bangumi.search("学生会", 0, false).await.unwrap();
        println!(
            "{:?} {:?}",
            started.elapsed(),
            page.items.iter().take(3).map(|a| &a.name_cn).collect::<Vec<_>>()
        );
        assert!(page.items.iter().any(|a| a.id == 2567));
    }

    #[tokio::test]
    async fn falls_back_to_mirror_and_keeps_official_cache_key() {
        let tmp = tempfile::tempdir().unwrap();
        let db = crate::database::connect(&tmp.path().join("test.db")).await.unwrap();
        let (mirror, seen) = stub_server(r#"{"id":1,"name":"x","images":{"large":"http://img.mirror.test/pic/cover/l/a.jpg"}}"#).await;
        let network = crate::config::NetworkSettings {
            bangumi_mirror: crate::config::BangumiMirror::Custom,
            bangumi_api_url: mirror,
            bangumi_image_url: "https://img.mirror.test".into(),
            ..Default::default()
        };
        let mut bangumi = Bangumi::new(Arc::new(Http::new(&network, db.clone()).unwrap()));
        // 端口 1 无服务：模拟官方接口连不上
        bangumi.official_api = "http://127.0.0.1:1".into();

        let body = bangumi.get("/v0/subjects/1", Duration::from_secs(60)).await.unwrap();
        assert!(body.contains("http://lain.bgm.tv/pic/cover/l/a.jpg"), "{body}");
        assert!(bangumi.official_down());
        assert_eq!(seen.lock().unwrap().as_slice(), ["/v0/subjects/1"]);

        let key: (String,) = sqlx::query_as("SELECT key FROM http_cache").fetch_one(&db).await.unwrap();
        assert_eq!(key.0, format!("{API}/v0/subjects/1"));

        // 熔断期间直接走备用源
        bangumi.request("/v0/subjects/2", None).await.unwrap();
        assert_eq!(seen.lock().unwrap().len(), 2);
    }

    #[tokio::test]
    async fn client_errors_stay_official_and_server_errors_skip_breaker() {
        let tmp = tempfile::tempdir().unwrap();
        let db = crate::database::connect(&tmp.path().join("test.db")).await.unwrap();
        let (mirror, seen) = stub_server(r#"{"id":1}"#).await;
        let network = crate::config::NetworkSettings {
            bangumi_mirror: crate::config::BangumiMirror::Custom,
            bangumi_api_url: mirror,
            ..Default::default()
        };
        let mut bangumi = Bangumi::new(Arc::new(Http::new(&network, db).unwrap()));

        let (bad_request, _) = stub_server_with("400 Bad Request", "{}").await;
        bangumi.official_api = bad_request;
        assert!(bangumi.request("/v0/subjects/1", None).await.is_err());
        assert!(seen.lock().unwrap().is_empty(), "4xx 不换源");
        assert!(!bangumi.official_down());

        let (unavailable, _) = stub_server_with("503 Service Unavailable", "{}").await;
        bangumi.official_api = unavailable;
        assert_eq!(bangumi.request("/v0/subjects/1", None).await.unwrap(), r#"{"id":1}"#);
        assert_eq!(seen.lock().unwrap().len(), 1, "5xx 这次换源");
        assert!(!bangumi.official_down(), "5xx 不熔断");
    }

    #[tokio::test]
    async fn without_mirror_errors_stay_official() {
        let tmp = tempfile::tempdir().unwrap();
        let db = crate::database::connect(&tmp.path().join("test.db")).await.unwrap();
        let mut bangumi = Bangumi::new(Arc::new(Http::new(&Default::default(), db).unwrap()));
        bangumi.official_api = "http://127.0.0.1:1".into();
        let started = Instant::now();
        let err = bangumi.request("/v0/subjects/1", None).await.unwrap_err();
        assert!(
            matches!(
                err,
                AppError::Localized {
                    code: "network",
                    key: "bangumiUnreachable",
                    ..
                }
            ),
            "{err:?}"
        );
        // Windows 上连接被拒约需 2 秒；带重试时至少三次连接加 2 秒退避
        assert!(started.elapsed() < Duration::from_secs(4), "连不上时只试一次，不重试");
        assert!(bangumi.official_unreachable());
        bangumi.set_official_reachable(true);
        assert!(!bangumi.official_unreachable());
    }

    #[tokio::test]
    async fn without_mirror_server_errors_still_retry() {
        let tmp = tempfile::tempdir().unwrap();
        let db = crate::database::connect(&tmp.path().join("test.db")).await.unwrap();
        let mut bangumi = Bangumi::new(Arc::new(Http::new(&Default::default(), db).unwrap()));
        let (unavailable, seen) = stub_server_with("503 Service Unavailable", "{}").await;
        bangumi.official_api = unavailable;
        assert!(matches!(bangumi.request("/v0/subjects/1", None).await, Err(AppError::Network(_))));
        assert_eq!(seen.lock().unwrap().len(), 3, "5xx 照常重试，共 3 次");
        assert!(!bangumi.official_unreachable(), "5xx 不算连不上");
    }

    async fn age(db: &SqlitePool, secs: i64) {
        sqlx::query("UPDATE http_cache SET fetched_at = fetched_at - ?")
            .bind(secs)
            .execute(db)
            .await
            .unwrap();
    }

    async fn bangumi_at(official: String) -> (Bangumi, SqlitePool, tempfile::TempDir) {
        let tmp = tempfile::tempdir().unwrap();
        let db = crate::database::connect(&tmp.path().join("test.db")).await.unwrap();
        let mut bangumi = Bangumi::new(Arc::new(Http::new(&Default::default(), db.clone()).unwrap()));
        bangumi.official_api = official;
        (bangumi, db, tmp)
    }

    #[tokio::test]
    async fn stale_detail_is_served_locally_while_official_hangs() {
        let (hang, seen) = hang_server().await;
        let (bangumi, db, _tmp) = bangumi_at(hang).await;
        assert!(bangumi.detail_cached(7).await.is_none(), "没有缓存时不请求");
        subject(&db, 7, "A", "2026-01-01", 3).await;
        let hit = bangumi.detail_cached(7).await.unwrap();
        assert!(hit.stale && hit.data.episodes.is_empty(), "缺章节算不完整");
        chapters(&db, 7, 3, 0, "2026-01-01").await;
        assert!(!bangumi.detail_cached(7).await.unwrap().stale);
        age(&db, 7 * 24 * 3600).await;
        let hit = bangumi.detail_cached(7).await.unwrap();
        assert!(hit.stale);
        assert_eq!(hit.data.episodes.len(), 3);

        let started = Instant::now();
        let parts = bangumi.catalog_parts(7, true, true, Duration::from_secs(60)).await;
        assert!(started.elapsed() < Duration::from_secs(2), "有旧缓存就不等网络");
        assert!(parts.stale && parts.fetched_at > 0);
        assert_eq!((parts.mains.unwrap().len(), parts.summary.unwrap().eps), (3, Some(3)));
        assert!(seen.lock().unwrap().is_empty(), "只读本地，不发请求");

        // 更新时等到上限仍没有结果：退回旧章节，而不是当作没有章节
        let parts = bangumi.catalog_parts(7, false, true, Duration::from_millis(1200)).await;
        assert!(parts.stale);
        assert_eq!(parts.mains.unwrap().len(), 3);
        assert!(!seen.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn first_open_does_not_wait_long_for_chapters() {
        let (hang, _) = hang_server().await;
        let (bangumi, db, _tmp) = bangumi_at(hang).await;
        subject(&db, 7, "A", "2026-01-01", 3).await;
        let started = Instant::now();
        let hit = bangumi.detail_first(7).await.unwrap();
        assert!(started.elapsed() < FIRST_PAINT_WAIT + Duration::from_secs(2));
        assert!(hit.stale && hit.data.episodes.is_empty());
    }

    #[tokio::test]
    async fn failed_refresh_is_not_repeated_while_a_stale_copy_exists() {
        let (down, seen) = stub_server_with("503 Service Unavailable", "{}").await;
        let (bangumi, db, _tmp) = bangumi_at(down).await;
        subject(&db, 7, "A", "2026-01-01", 3).await;
        age(&db, 7 * 24 * 3600).await;
        let count = || seen.lock().unwrap().len();
        assert_eq!(bangumi.subject(7).await.unwrap().name, "A");
        assert_eq!(count(), 3);
        assert_eq!(bangumi.subject(7).await.unwrap().name, "A");
        assert_eq!(count(), 3, "刚失败过：直接用旧缓存");
        // 没有旧缓存的接口照常请求，不受影响
        assert!(bangumi.subject(8).await.is_err());
        assert_eq!(count(), 6);
        // 网络检测或改了网络设置后重新请求
        bangumi.set_official_reachable(true);
        bangumi.subject(7).await.unwrap();
        assert_eq!(count(), 9);
        // 「再试一次」（试连一次再重取页面资料）同样重新请求
        bangumi.probe_official().await;
        assert_eq!(count(), 10);
        bangumi.subject(7).await.unwrap();
        assert_eq!(count(), 13);
    }

    /// 等 `delay` 后不回应、直接断开
    async fn drop_server(delay: Duration) -> (String, Arc<AtomicU64>) {
        use tokio::io::AsyncReadExt;
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let hits = Arc::new(AtomicU64::new(0));
        let log = hits.clone();
        tokio::spawn(async move {
            while let Ok((mut sock, _)) = listener.accept().await {
                log.fetch_add(1, Ordering::SeqCst);
                tokio::spawn(async move {
                    let _ = sock.read(&mut [0u8; 8192]).await;
                    tokio::time::sleep(delay).await;
                });
            }
        });
        (format!("http://{addr}"), hits)
    }

    #[tokio::test]
    async fn mirror_retries_blips_but_not_slow_failures() {
        let run = |delay| async move {
            let (mirror, hits) = drop_server(delay).await;
            let (mut bangumi, _tmp) = search_bangumi(Some(mirror)).await;
            let (down, _) = stub_server_with("503 Service Unavailable", "{}").await;
            bangumi.official_api = down;
            assert!(bangumi.request("/v0/subjects/1", None).await.is_err());
            hits.load(Ordering::SeqCst)
        };
        let (blip, slow) = tokio::join!(run(Duration::ZERO), run(MIRROR_RETRY_WITHIN + Duration::from_millis(500)));
        assert_eq!(blip, 3, "瞬间断开照常重试");
        assert_eq!(slow, 1, "等很久才失败的不再重试");
    }

    #[tokio::test]
    async fn fetch_status_tells_which_step_failed() {
        let issue = |kind, status| Some(Issue { kind, status });
        let failed = |part, official| {
            Some(FetchStatus {
                part,
                active: None,
                official,
                mirror: None,
            })
        };
        // 没连上
        let (bangumi, _db, _tmp) = bangumi_at("http://127.0.0.1:1".into()).await;
        assert_eq!(bangumi.fetch_status(7), None);
        assert!(bangumi.subject(7).await.is_err());
        assert_eq!(bangumi.fetch_status(7), failed(FetchPart::Subject, issue(IssueKind::NoConnection, None)));
        assert_eq!(bangumi.fetch_status(70), None, "只看这一部番");
        bangumi.forget_failures(7);
        assert_eq!(bangumi.fetch_status(7), None);

        // 连上了，没有响应就断开
        let (silent, _) = drop_server(Duration::ZERO).await;
        let (bangumi, _db, _tmp) = bangumi_at(silent).await;
        assert!(bangumi.episodes(7).await.is_err());
        assert_eq!(bangumi.fetch_status(7), failed(FetchPart::Episodes, issue(IssueKind::NoResponse, None)));

        // 连上了，服务器报错、没有这个条目、返回报错网页
        for (status, body, kind, code) in [
            ("503 Service Unavailable", "{}", IssueKind::Server, Some(503)),
            ("404 Not Found", "{}", IssueKind::NotFound, Some(404)),
            ("200 OK", "<p>Chobits Said</p>", IssueKind::BadContent, None),
        ] {
            let (server, _) = stub_server_with(status, body).await;
            let (bangumi, _db, _tmp) = bangumi_at(server).await;
            assert!(bangumi.subject(7).await.is_err());
            assert_eq!(bangumi.fetch_status(7), failed(FetchPart::Subject, issue(kind, code)), "{status}");
        }
    }

    #[tokio::test]
    async fn fetch_status_follows_official_then_mirror_and_clears() {
        let (hang, _) = hang_server().await;
        let (mut bangumi, _tmp) = search_bangumi(Some(hang)).await;
        let (down, _) = stub_server_with("503 Service Unavailable", "{}").await;
        bangumi.official_api = down;
        // 官方报错后正在等备用源；请求被取消（离开页面）后不留下「正在访问」
        assert!(within(Duration::from_millis(1500), bangumi.subject(7)).await.is_none());
        assert_eq!(bangumi.fetch_status(7), None);
        let status = async {
            tokio::time::sleep(Duration::from_millis(1200)).await;
            bangumi.fetch_status(7)
        };
        let (_, status) = tokio::join!(within(Duration::from_millis(1800), bangumi.subject(7)), status);
        let status = status.unwrap();
        assert_eq!(status.active, Some(FetchSource::Mirror));
        assert_eq!(status.official.map(|i| i.status), Some(Some(503)));

        // 成功后不留记录
        let (ok, _) = stub_server(r#"{"id":7,"name":"A"}"#).await;
        let (bangumi, _db, _tmp) = bangumi_at(ok).await;
        bangumi.subject(7).await.unwrap();
        assert_eq!(bangumi.fetch_status(7), None);
    }

    #[tokio::test]
    async fn probe_reaches_origin_instead_of_edge_cache() {
        let (official, seen) = stub_server(r#"{"id":1}"#).await;
        let (bangumi, _db, _tmp) = bangumi_at(official).await;
        assert!(!bangumi.probe_official().await);
        tokio::time::sleep(Duration::from_millis(5)).await;
        assert!(!bangumi.probe_official().await);
        let seen = seen.lock().unwrap();
        assert!(seen[0].starts_with("/v0/subjects/1?_="), "{seen:?}");
        assert_ne!(seen[0], seen[1], "每次地址不同，CDN 不会拿边缘缓存应付");
    }

    #[tokio::test]
    async fn html_error_page_with_200_is_not_cached() {
        let tmp = tempfile::tempdir().unwrap();
        let db = crate::database::connect(&tmp.path().join("test.db")).await.unwrap();
        let mut bangumi = Bangumi::new(Arc::new(Http::new(&Default::default(), db.clone()).unwrap()));
        let (page, seen) = stub_server("</table></table>\n<p><b>Chobits Said</b>: Can not connect to MySQL server</p>").await;
        bangumi.official_api = page;
        // 有好缓存时：报错网页不覆盖它，按请求失败回退到旧缓存
        cache(&db, "/calendar", json!([{"weekday": {"id": 1}, "items": []}])).await;
        sqlx::query("UPDATE http_cache SET fetched_at = 0").execute(&db).await.unwrap();
        let cal = bangumi.calendar(Fetch::Refresh).await.unwrap();
        assert_eq!(cal.data.len(), 1);
        assert_eq!(seen.lock().unwrap().len(), 3, "当作服务端暂时出错，照常重试");
        // 旧版缓存下来的报错网页：丢弃后重新请求，而不是一直解析失败
        sqlx::query("UPDATE http_cache SET body = '<p>Chobits Said</p>', fetched_at = strftime('%s','now')")
            .execute(&db)
            .await
            .unwrap();
        assert!(matches!(bangumi.calendar(Fetch::Cached).await, Err(AppError::Network(_))));
        let left: (i64,) = sqlx::query_as("SELECT COUNT(*) FROM http_cache").fetch_one(&db).await.unwrap();
        assert_eq!(left.0, 0);
    }

    /// 联网：两个预设备用源返回的条目与官方一致。`cargo test --lib -- --ignored live_mirror`
    #[tokio::test]
    #[ignore]
    async fn live_mirror_presets_match_official() {
        use crate::config::{BangumiMirror, NetworkSettings};
        let tmp = tempfile::tempdir().unwrap();
        let db = crate::database::connect(&tmp.path().join("test.db")).await.unwrap();
        let official = Bangumi::new(Arc::new(Http::new(&Default::default(), db.clone()).unwrap()));
        let expected = official.request("/v0/subjects/100", None).await.unwrap();
        let expected: serde_json::Value = serde_json::from_str(&expected).unwrap();
        for preset in [BangumiMirror::BgmLat, BangumiMirror::Anibt] {
            let network = NetworkSettings {
                bangumi_mirror: preset,
                ..Default::default()
            };
            let mut b = Bangumi::new(Arc::new(Http::new(&network, db.clone()).unwrap()));
            b.official_api = "http://127.0.0.1:1".into();
            let got: serde_json::Value = serde_json::from_str(&b.request("/v0/subjects/100", None).await.unwrap()).unwrap();
            assert_eq!(got["images"], expected["images"], "{preset:?}");
            assert_eq!(got["name"], expected["name"], "{preset:?}");
            let found = b
                .request("/v0/search/subjects?limit=5&offset=0", Some(&json!({"keyword": "葬送的芙莉莲"})))
                .await
                .unwrap();
            assert!(
                found.contains("lain.bgm.tv") && !found.contains("bgm.lat/pic") && !found.contains("anibt"),
                "{preset:?}"
            );
        }
    }

    #[test]
    fn film_runtime_formats() {
        let subject = |runtime: &str| {
            serde_json::from_value::<RawSubject>(json!({"id": 1, "platform": "剧场版", "infobox": [{"key": "片长", "value": runtime}]})).unwrap()
        };
        for (text, minutes) in [
            ("112分钟", 112),
            ("1小时52分", 112),
            ("1h52m", 112),
            ("1:52:00", 112),
            ("2時間", 120),
            ("25分", 25),
        ] {
            assert_eq!(subject(text).runtime_minutes(), Some(minutes), "{text}");
        }
        assert!(is_film(&subject("1h52m")) && !is_film(&subject("25分")));
    }
}
