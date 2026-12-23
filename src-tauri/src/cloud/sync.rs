//! 追番与观看进度的账号同步（ADR 0012）。合并规则见 [`super::merge`]，接口见 `docs/dev/cloud-api.md`。
//!
//! 一轮同步：拉取云端改动记进 `cloud_sync_item` → 与本机逐项合并并应用 → 把本机改动提交上去。
//! 云端只在客户端见过最新版本时才接受提交，否则返回现在的内容，合并后再交。任何一步中断都可以从头再来。
//! 本机改动不靠各处埋点：拿现在的内容和上次合并后的比，离线、未登录期间的改动与取消追番同样认得出。
//!
//! 同步只搬追番和进度，不下载：同步来的追番带着「待确认下载」标记，资源库模式下由用户确认后才开始

use std::collections::{BTreeSet, HashMap, HashSet};
use std::sync::Mutex as StdMutex;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sqlx::{SqliteConnection, SqlitePool};
use tokio::sync::Notify;

use super::merge::{self, Base, Data, Follow, Progress};
use super::{Session, accounts_supported, base_url, check, clear_session, error_of, load, request, session, unreachable};
use crate::commands::subscription::unsubscribe_only;
use crate::core::host::Host;
use crate::core::{AppError, AppResult, policy};
use crate::downloader::runner::{EVENT_DOWNLOADS_CHANGED, EVENT_LIBRARY_CHANGED};
use crate::library::progress::{self, EpisodeKey};
use crate::scheduler::EVENT_SUBSCRIPTIONS_CHANGED;
use crate::subscription::rules;
use crate::subscription::service::{MAX_EPISODE, Subscription, SubscriptionService, episode_set, format_episode_set, join_tiers, parse_tiers};

const STATE_KEY: &str = "cloud_sync";
pub const EVENT_SYNC_CHANGED: &str = "cloud-sync-changed";
const TIMEOUT: Duration = Duration::from_secs(20);
/// 多久看一次本机有没有改动。有改动只多发一个请求；间隔短，手机看到一半切走时云端也只差几秒
const TICK: Duration = Duration::from_secs(10);
const BACKOFF_FIRST: Duration = Duration::from_secs(30);
/// 本机没有改动时多久拉一次：界面在用 / 没人在用
const PULL_ACTIVE: Duration = Duration::from_secs(3 * 60);
const PULL_IDLE: Duration = Duration::from_secs(30 * 60);
const BACKOFF_MAX: Duration = Duration::from_secs(10 * 60);
/// 一次提交的条数与字节数（服务端上限 500 条、512 KB）
const PUSH_ITEMS: usize = 200;
const PUSH_BYTES: usize = 200 * 1024;
/// 提交遇到冲突后重新合并的次数；还不行就等下一轮
const ROUNDS: usize = 4;

/// 同一时刻只跑一轮同步
static SYNCING: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
static WAKE: Notify = Notify::const_new();

#[derive(Default)]
struct Runtime {
    syncing: bool,
    error: Option<Value>,
    failures: u32,
    next_try: Option<Instant>,
    last_pull: Option<Instant>,
    /// 服务端拒收的内容（超长、条数已满）：内容没变就不再提交
    rejected: Option<HashMap<String, Value>>,
}

static RUNTIME: StdMutex<Option<Runtime>> = StdMutex::new(None);

fn runtime<T>(f: impl FnOnce(&mut Runtime) -> T) -> T {
    f(RUNTIME.lock().unwrap_or_else(|e| e.into_inner()).get_or_insert_default())
}

/// 同步进行到哪里。绑定账号：换成别的账号登录时先停下，由用户决定要不要把这台设备的数据合并过去
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct SyncState {
    base_url: String,
    account: String,
    enabled: bool,
    cursor: i64,
    generation: Option<String>,
    last_synced_at: Option<i64>,
}

impl SyncState {
    fn new(base: &str, account: &str) -> Self {
        Self {
            base_url: base.to_owned(),
            account: account.to_owned(),
            enabled: true,
            cursor: 0,
            generation: None,
            last_synced_at: None,
        }
    }

    fn belongs_to(&self, base: &str, account: &str) -> bool {
        self.base_url == base && self.account == account
    }
}

async fn save_state(db: &mut SqliteConnection, state: &SyncState) -> AppResult<()> {
    sqlx::query("INSERT INTO app_settings (key, value) VALUES (?, ?) ON CONFLICT(key) DO UPDATE SET value = excluded.value, updated_at = CURRENT_TIMESTAMP")
        .bind(STATE_KEY)
        .bind(serde_json::to_string(state)?)
        .execute(db)
        .await?;
    Ok(())
}

/// 这个账号的同步状态。`Err` 是之前绑定的另一个账号
async fn bound_state(db: &SqlitePool, base: &str, account: &str) -> AppResult<Result<SyncState, String>> {
    let Some(state) = load::<SyncState>(db, STATE_KEY).await else {
        return Ok(Ok(SyncState::new(base, account)));
    };
    if state.belongs_to(base, account) {
        return Ok(Ok(state));
    }
    let synced: bool = sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM cloud_sync_item)").fetch_one(db).await?;
    // 之前那个账号什么都没同步过，不用问
    Ok(if synced { Err(state.account) } else { Ok(SyncState::new(base, account)) })
}

// ---------- 对外 ----------

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncStatus {
    pub enabled: bool,
    pub syncing: bool,
    /// 上次成功的时间（Unix 毫秒）
    pub last_synced_at: Option<i64>,
    pub error: Option<Value>,
    /// 这台设备之前同步的是另一个账号：等用户决定
    pub previous_account: Option<String>,
}

/// 没登录（或这个版本不提供账号）时为 None
pub async fn status(host: &Host) -> AppResult<Option<SyncStatus>> {
    let Some((base, session)) = signed_in(host).await else { return Ok(None) };
    let state = bound_state(&host.db, &base, &session.user.email).await?;
    let (syncing, error) = runtime(|r| (r.syncing, r.error.clone()));
    Ok(Some(match state {
        Ok(s) => SyncStatus {
            enabled: s.enabled,
            syncing,
            last_synced_at: s.last_synced_at,
            error,
            previous_account: None,
        },
        Err(previous) => SyncStatus {
            enabled: false,
            syncing: false,
            last_synced_at: None,
            error: None,
            previous_account: Some(previous),
        },
    }))
}

async fn signed_in(host: &Host) -> Option<(String, Session)> {
    let base = base_url().filter(|_| accounts_supported())?;
    let session = session(&host.db, &base).await?;
    Some((base, session))
}

/// 让后台尽快同步一次（登录、换密码后）
pub fn kick() {
    runtime(|r| r.next_try = None);
    WAKE.notify_one();
}

/// 立即同步并等它做完
pub async fn sync_now(host: &Host) -> AppResult<Option<SyncStatus>> {
    if let Some((base, session)) = signed_in(host).await {
        run(host, &base, &session, true).await?;
    }
    status(host).await
}

/// 开关同步。关掉只是停下，本机与云端的数据都不动；再打开时接着上次的位置
pub async fn set_enabled(host: &Host, enabled: bool) -> AppResult<Option<SyncStatus>> {
    if let Some((base, session)) = signed_in(host).await {
        let _guard = SYNCING.lock().await;
        if let Ok(mut state) = bound_state(&host.db, &base, &session.user.email).await? {
            state.enabled = enabled;
            save_state(&mut *host.db.acquire().await?, &state).await?;
            runtime(|r| r.error = None);
        }
    }
    if enabled {
        kick();
    }
    status(host).await
}

/// 用户确认把这台设备的追番与进度合并到现在登录的账号：忘掉上一个账号的对照，按第一次同步处理
pub async fn adopt(host: &Host) -> AppResult<Option<SyncStatus>> {
    if let Some((base, session)) = signed_in(host).await {
        adopt_at(host, &base, &session.user.email).await?;
        kick();
    }
    status(host).await
}

async fn adopt_at(host: &Host, base: &str, account: &str) -> AppResult<()> {
    let _guard = SYNCING.lock().await;
    let mut tx = host.db.begin_with("BEGIN IMMEDIATE").await?;
    sqlx::query("DELETE FROM cloud_sync_item").execute(&mut *tx).await?;
    save_state(&mut tx, &SyncState::new(base, account)).await?;
    tx.commit().await?;
    runtime(|r| *r = Runtime::default());
    Ok(())
}

// ---------- 后台循环 ----------

pub fn spawn(host: Host) {
    if base_url().is_none() || !accounts_supported() {
        return;
    }
    Host::spawn(async move {
        let cancel = host.cancel_token().clone();
        loop {
            let woken = tokio::select! {
                _ = tokio::time::sleep(TICK) => false,
                _ = WAKE.notified() => true,
                _ = cancel.cancelled() => break,
            };
            if let Err(e) = tick(&host, woken).await {
                tracing::debug!(error = %e, "账号同步失败，稍后再试");
            }
        }
    });
}

async fn tick(host: &Host, woken: bool) -> AppResult<()> {
    #[cfg(target_os = "android")]
    if !crate::android::foreground() {
        return Ok(());
    }
    if runtime(|r| r.next_try.is_some_and(|t| Instant::now() < t)) {
        return Ok(());
    }
    let Some((base, session)) = signed_in(host).await else { return Ok(()) };
    let active = chrono::Utc::now().timestamp() - host.ui_active_at.load(Ordering::Relaxed) <= super::ACTIVE_WINDOW_SECS;
    let every = if active { PULL_ACTIVE } else { PULL_IDLE };
    let pull = woken || runtime(|r| r.last_pull.is_none_or(|t| t.elapsed() >= every));
    if !pull && !has_local_changes(&host.db).await? {
        return Ok(());
    }
    // Android 只在前台联网，离开时中断；这点流量不受「计费网络」限制
    #[cfg(target_os = "android")]
    return crate::android::while_online(run(host, &base, &session, pull)).await;
    #[cfg(not(target_os = "android"))]
    run(host, &base, &session, pull).await
}

async fn has_local_changes(db: &SqlitePool) -> AppResult<bool> {
    if has_sent(db).await? {
        return Ok(true);
    }
    // 云端拒收过的不算：等下一次定期同步时，内容变了才会再交
    let fresh = |kind: &str, id: i64, key: &str| runtime(|r| r.rejected.as_ref().is_none_or(|seen| !seen.contains_key(&push_key(kind, id, key))));
    if dirty_progress(db).await?.iter().any(|(id, key)| fresh("progress", *id, &key.to_string())) {
        return Ok(true);
    }
    Ok(dirty_follows(db).await?.iter().any(|id| fresh("follow", *id, "")))
}

/// `pull` 为假时只提交本机改动，省一个请求；云端有新内容会以冲突的形式告诉我们
async fn run(host: &Host, base: &str, session: &Session, pull: bool) -> AppResult<()> {
    let _guard = SYNCING.lock().await;
    let Ok(mut state) = bound_state(&host.db, base, &session.user.email).await? else {
        return Ok(());
    };
    if !state.enabled {
        return Ok(());
    }
    // 中途被取消（Android 离开前台）时也要把「同步中」去掉
    struct Running<'a>(&'a Host);
    impl Drop for Running<'_> {
        fn drop(&mut self) {
            runtime(|r| r.syncing = false);
            self.0.emit(EVENT_SYNC_CHANGED);
        }
    }
    runtime(|r| r.syncing = true);
    let running = Running(host);
    host.emit(EVENT_SYNC_CHANGED);
    let result = sync_once(host, base, session, &mut state, pull).await;
    runtime(|r| {
        if pull {
            r.last_pull = Some(Instant::now());
        }
        match &result {
            Ok(()) => {
                r.error = None;
                r.failures = 0;
                r.next_try = None;
            }
            Err(e) => {
                r.error = serde_json::to_value(e).ok();
                r.failures = r.failures.saturating_add(1);
                r.next_try = Some(Instant::now() + backoff(r.failures));
            }
        }
    });
    drop(running);
    result
}

/// 第 n 次连续失败后等多久：30 秒起每次翻倍，最多 10 分钟
fn backoff(failures: u32) -> Duration {
    let factor = 1u32.checked_shl(failures.saturating_sub(1).min(16)).unwrap_or(u32::MAX);
    BACKOFF_FIRST.saturating_mul(factor).min(BACKOFF_MAX)
}

/// 这一轮改动了本机的什么。结束、失败或中途取消（Android 离开前台）时都通知界面
struct Changed<'a> {
    host: &'a Host,
    follows: bool,
    progress: bool,
    /// 选源偏好变了、要重新选集的追番
    reselect: BTreeSet<i64>,
}

impl Drop for Changed<'_> {
    fn drop(&mut self) {
        if self.follows {
            self.host.emit(EVENT_SUBSCRIPTIONS_CHANGED);
            self.host.emit(EVENT_DOWNLOADS_CHANGED);
        }
        if self.progress {
            self.host.emit(EVENT_LIBRARY_CHANGED);
        }
    }
}

async fn sync_once(host: &Host, base: &str, session: &Session, state: &mut SyncState, pull: bool) -> AppResult<()> {
    if state.last_synced_at.is_none() {
        progress::backfill_from_media(&host.db).await?;
    }
    let mut changed = Changed {
        host,
        follows: false,
        progress: false,
        reselect: BTreeSet::new(),
    };
    let result = rounds(host, base, session, state, pull, &mut changed).await;
    // 中途失败时，已经合并进来的部分照样生效
    if changed.follows {
        reselect(host, &changed.reselect).await;
    }
    drop(changed);
    result?;
    state.last_synced_at = Some(chrono::Utc::now().timestamp_millis());
    save_state(&mut *host.db.acquire().await?, state).await
}

async fn rounds(host: &Host, base: &str, session: &Session, state: &mut SyncState, pull_first: bool, changed: &mut Changed<'_>) -> AppResult<()> {
    for round in 0..ROUNDS {
        // 从没拉过时一定先拉，免得把第一次合并当成单方面提交；上次提交没收到回应时也先拉，弄清云端存没存
        if pull_first || round > 0 || state.generation.is_none() || has_sent(&host.db).await? {
            pull(host, base, session, state).await?;
        }
        let mut pushes = merge_follows(host, changed).await?;
        pushes.extend(merge_progress(&host.db, changed).await?);
        if !push(host, base, session, state, pushes).await? {
            return Ok(());
        }
    }
    tracing::debug!("账号同步多次冲突，下一轮再试");
    Ok(())
}

async fn reselect(host: &Host, ids: &BTreeSet<i64>) {
    let _effects = host.gate.effects.read().await;
    if !host.gate.open() {
        return;
    }
    let settings = host.settings.read().await.clone();
    let _guard = host.refresh_lock.lock().await;
    for id in ids {
        match SubscriptionService::live(host).reevaluate(*id, &settings).await {
            Ok(n) if n > 0 => host.download_notify.notify_one(),
            Ok(_) => {}
            Err(e) => tracing::warn!(id, error = %e, "同步后重新选集失败"),
        }
    }
}

// ---------- 请求 ----------

async fn call<T: for<'de> Deserialize<'de>>(
    host: &Host,
    base: &str,
    session: &Session,
    method: reqwest::Method,
    path: &str,
    body: Option<&Value>,
) -> AppResult<T> {
    let (status, text) = request(host, base, method, path, body, Some(&session.token), TIMEOUT)
        .await
        .map_err(unreachable)?;
    if status == 401 && error_of(&text).0 == "session_invalid" {
        clear_session(&host.db, Some(base), Some(&session.token)).await?;
    }
    check(status, &text)?;
    serde_json::from_str(&text).map_err(|_| unreachable(AppError::Network("云服务返回的内容无效".into())))
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Item {
    kind: String,
    subject_id: i64,
    #[serde(default)]
    episode_key: String,
    rev: i64,
    #[serde(default)]
    data: Value,
}

impl Item {
    /// 不认识的种类（更新的版本写的）、对不上格式的内容都跳过
    fn usable(&self) -> bool {
        self.subject_id > 0
            && match self.kind.as_str() {
                "follow" => self.episode_key.is_empty() && (self.data.is_object() || self.data.is_null()),
                "progress" => self.data.is_object() && EpisodeKey::parse(&self.episode_key).is_ok_and(|k| k.to_string() == self.episode_key),
                _ => false,
            }
    }
}

#[derive(Deserialize)]
struct Pulled {
    generation: String,
    rev: i64,
    next: i64,
    more: bool,
    items: Vec<Item>,
}

/// 拉到的内容正是上次没收到回应的那份提交：按提交成功处理，之后本机再改（包括改回去）才认得出来
async fn settle_sent(db: &mut SqliteConnection, item: &Item) -> AppResult<()> {
    let row: Option<(String, String)> =
        sqlx::query_as("SELECT sent, remote FROM cloud_sync_item WHERE kind = ? AND subject_id = ? AND episode_key = ? AND sent IS NOT NULL AND rev < ?")
            .bind(&item.kind)
            .bind(item.subject_id)
            .bind(&item.episode_key)
            .bind(item.rev)
            .fetch_optional(&mut *db)
            .await?;
    let Some((sent, seen)) = row else { return Ok(()) };
    let Ok(sent) = serde_json::from_str::<Sent>(&sent) else { return Ok(()) };
    // 位置是小数，来回转存后末位可能不同
    let progress = |v: &Value| serde_json::from_value::<Progress>(v.clone()).ok();
    let same = sent.data == item.data || item.kind == "progress" && progress(&sent.data).zip(progress(&item.data)).is_some_and(|(a, b)| a.same(&b));
    let saved = item.kind == "follow"
        && match (&item.data, &sent.data, object(&seen)) {
            (Value::Object(remote), Value::Object(sent), Some(seen)) => merge::was_saved(remote, sent, &seen),
            _ => false,
        };
    if same || saved {
        // 别处接着改过的仍要合并，不算已合并到这个版本
        sqlx::query(
            "UPDATE cloud_sync_item SET base = ?, local_mark = ?, merged_rev = CASE WHEN ? THEN ? ELSE merged_rev END
             WHERE kind = ? AND subject_id = ? AND episode_key = ?",
        )
        .bind(sent.base.to_string())
        .bind(&sent.mark)
        .bind(same)
        .bind(item.rev)
        .bind(&item.kind)
        .bind(item.subject_id)
        .bind(&item.episode_key)
        .execute(db)
        .await?;
    }
    Ok(())
}

/// 记下云端的内容，等合并。旧版本不覆盖新版本
async fn store_remote(db: &mut SqliteConnection, item: &Item) -> AppResult<()> {
    sqlx::query(
        "INSERT INTO cloud_sync_item (kind, subject_id, episode_key, rev, remote) VALUES (?, ?, ?, ?, ?)
         ON CONFLICT(kind, subject_id, episode_key) DO UPDATE SET rev = excluded.rev, remote = excluded.remote, sent = NULL WHERE excluded.rev > cloud_sync_item.rev",
    )
    .bind(&item.kind)
    .bind(item.subject_id)
    .bind(&item.episode_key)
    .bind(item.rev)
    .bind(item.data.to_string())
    .execute(db)
    .await?;
    Ok(())
}

async fn pull(host: &Host, base: &str, session: &Session, state: &mut SyncState) -> AppResult<()> {
    let mut restarted = false;
    loop {
        let path = format!("/v1/sync?since={}", state.cursor);
        let page: Pulled = call(host, base, session, reqwest::Method::GET, &path, None).await?;
        let mut tx = host.db.begin_with("BEGIN IMMEDIATE").await?;
        // 云端从备份恢复过：原来的位置和对照都不可信，按第一次同步重新合并（不会删追番）
        let rewound = page.rev < state.cursor || state.generation.as_ref().is_some_and(|g| *g != page.generation);
        state.generation = Some(page.generation);
        if rewound && !restarted {
            restarted = true;
            tracing::info!("云端同步数据换过版本，重新合并");
            sqlx::query("DELETE FROM cloud_sync_item").execute(&mut *tx).await?;
            state.cursor = 0;
            save_state(&mut tx, state).await?;
            tx.commit().await?;
            continue;
        }
        for item in page.items.iter().filter(|i| i.usable()) {
            settle_sent(&mut tx, item).await?;
            store_remote(&mut tx, item).await?;
        }
        if !page.more {
            // 云端的都看过了：没出现的提交就是没存上，照常再交
            sqlx::query("UPDATE cloud_sync_item SET sent = NULL WHERE sent IS NOT NULL")
                .execute(&mut *tx)
                .await?;
        }
        state.cursor = page.next;
        save_state(&mut tx, state).await?;
        tx.commit().await?;
        if !page.more {
            return Ok(());
        }
    }
}

/// 发出前记下的提交，收到结果就清掉
#[derive(Serialize, Deserialize)]
struct Sent {
    data: Value,
    base: Value,
    mark: Option<String>,
}

async fn remember_sent(db: &SqlitePool, batch: &[Push]) -> AppResult<()> {
    let mut tx = db.begin_with("BEGIN IMMEDIATE").await?;
    for p in batch {
        let sent = Sent {
            data: p.data.clone(),
            base: p.base.clone(),
            mark: p.mark.clone(),
        };
        sqlx::query(
            "INSERT INTO cloud_sync_item (kind, subject_id, episode_key, rev, remote, sent) VALUES (?, ?, ?, 0, 'null', ?)
             ON CONFLICT(kind, subject_id, episode_key) DO UPDATE SET sent = excluded.sent",
        )
        .bind(p.kind)
        .bind(p.subject_id)
        .bind(&p.episode_key)
        .bind(serde_json::to_string(&sent)?)
        .execute(&mut *tx)
        .await?;
    }
    tx.commit().await?;
    Ok(())
}

async fn has_sent(db: &SqlitePool) -> AppResult<bool> {
    Ok(sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM cloud_sync_item WHERE sent IS NOT NULL)")
        .fetch_one(db)
        .await?)
}

struct Push {
    kind: &'static str,
    subject_id: i64,
    episode_key: String,
    base_rev: i64,
    data: Value,
    /// 提交成功后记下的对照
    base: Value,
    mark: Option<String>,
}

impl Push {
    fn key(&self) -> String {
        push_key(self.kind, self.subject_id, &self.episode_key)
    }
}

fn push_key(kind: &str, subject_id: i64, episode_key: &str) -> String {
    format!("{kind}|{subject_id}|{episode_key}")
}

#[derive(Deserialize)]
#[serde(rename_all = "lowercase", tag = "status")]
enum Outcome {
    Ok { rev: i64 },
    Conflict { item: Item },
    Rejected { code: String },
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Pushed {
    generation: String,
    prev_rev: i64,
    rev: i64,
    results: Vec<Outcome>,
}

/// 分批提交。返回有没有冲突（要重新合并再交）
async fn push(host: &Host, base: &str, session: &Session, state: &mut SyncState, pushes: Vec<Push>) -> AppResult<bool> {
    let pushes: Vec<Push> = runtime(|r| match &r.rejected {
        Some(seen) => pushes.into_iter().filter(|p| seen.get(&p.key()).is_none_or(|data| *data != p.data)).collect(),
        None => pushes,
    });
    let mut conflict = false;
    let mut rest = pushes.as_slice();
    while !rest.is_empty() {
        let mut bytes = 0;
        let count = rest
            .iter()
            .take(PUSH_ITEMS)
            .take_while(|p| {
                bytes += p.data.to_string().len() + 120;
                bytes <= PUSH_BYTES
            })
            .count()
            .max(1);
        let (batch, next) = rest.split_at(count);
        rest = next;
        let items: Vec<Value> = batch
            .iter()
            .map(|p| json!({ "kind": p.kind, "subjectId": p.subject_id, "episodeKey": p.episode_key, "baseRev": p.base_rev, "data": p.data }))
            .collect();
        remember_sent(&host.db, batch).await?;
        let resp: Pushed = call(host, base, session, reqwest::Method::POST, "/v1/sync", Some(&json!({ "items": items }))).await?;
        if resp.results.len() != batch.len() {
            return Err(unreachable(AppError::Network("云服务返回的内容无效".into())));
        }
        let mut tx = host.db.begin_with("BEGIN IMMEDIATE").await?;
        for (p, outcome) in batch.iter().zip(&resp.results) {
            sqlx::query("UPDATE cloud_sync_item SET sent = NULL WHERE kind = ? AND subject_id = ? AND episode_key = ?")
                .bind(p.kind)
                .bind(p.subject_id)
                .bind(&p.episode_key)
                .execute(&mut *tx)
                .await?;
            match outcome {
                Outcome::Ok { rev } => {
                    runtime(|r| r.rejected.as_mut().and_then(|seen| seen.remove(&p.key())));
                    sqlx::query(
                        "INSERT INTO cloud_sync_item (kind, subject_id, episode_key, rev, remote, merged_rev, base, local_mark) VALUES (?, ?, ?, ?, ?, ?, ?, ?)
                         ON CONFLICT(kind, subject_id, episode_key) DO UPDATE SET rev = excluded.rev, remote = excluded.remote,
                           merged_rev = excluded.merged_rev, base = excluded.base, local_mark = excluded.local_mark",
                    )
                    .bind(p.kind)
                    .bind(p.subject_id)
                    .bind(&p.episode_key)
                    .bind(rev)
                    .bind(p.data.to_string())
                    .bind(rev)
                    .bind(p.base.to_string())
                    .bind(&p.mark)
                    .execute(&mut *tx)
                    .await?;
                }
                Outcome::Conflict { item } => {
                    conflict = true;
                    if item.usable() {
                        store_remote(&mut tx, item).await?;
                    }
                }
                Outcome::Rejected { code } => {
                    tracing::warn!(kind = p.kind, id = p.subject_id, episode = %p.episode_key, %code, "云端不接受这条同步内容");
                    runtime(|r| r.rejected.get_or_insert_default().insert(p.key(), p.data.clone()));
                }
            }
        }
        // 云端换过版本：当作冲突，下一次先重新拉取
        conflict |= state.generation.as_ref() != Some(&resp.generation);
        // 期间没有别的设备提交过：自己刚交的不用再拉一遍
        if resp.prev_rev == state.cursor {
            state.cursor = resp.rev;
        }
        save_state(&mut tx, state).await?;
        tx.commit().await?;
    }
    Ok(conflict)
}

// ---------- 追番 ----------

#[derive(sqlx::FromRow)]
struct Row {
    subject_id: i64,
    rev: i64,
    remote: String,
    merged_rev: i64,
    base: Option<String>,
    local_mark: Option<String>,
}

const ROW: &str = "SELECT subject_id, rev, remote, merged_rev, base, local_mark FROM cloud_sync_item";

fn object(text: &str) -> Option<Data> {
    match serde_json::from_str(text) {
        Ok(Value::Object(o)) => Some(o),
        _ => None,
    }
}

#[derive(sqlx::FromRow)]
struct AnimeInfo {
    id: i64,
    name: String,
    name_cn: String,
    cover: Option<String>,
    air_date: Option<String>,
    air_weekday: Option<i64>,
    eps: Option<i64>,
    score: Option<f64>,
    platform: Option<String>,
    aliases: String,
}

fn follow_data(sub: &Subscription, anime: &AnimeInfo) -> Data {
    let value = json!({
        "status": sub.status,
        "archivedAt": sub.archived_at,
        "groupName": sub.group_name,
        "pinnedVersion": sub.pinned_version,
        "resolution": sub.resolution,
        "subtitle": sub.subtitle,
        "acceptedDowngrade": sub.accepted_downgrade,
        "startEpisode": sub.start_episode,
        "skippedEpisodes": sub.skipped_episodes,
        "rangeConfirmed": sub.range_confirmed,
        "includeWords": sub.include_words,
        "excludeWords": sub.exclude_words,
        "includeAny": sub.include_any,
        "keyword": sub.keyword,
        "episodeOffset": sub.episode_offset,
        merge::CUSTOM_FEED: sub.custom_feed_url.is_some(),
        merge::FOLLOWED_AT: sub.created_at,
        merge::ANIME: {
            "name": anime.name,
            "nameCn": anime.name_cn,
            "cover": anime.cover,
            "airDate": anime.air_date,
            "airWeekday": anime.air_weekday,
            "eps": anime.eps,
            "score": anime.score,
            "platform": anime.platform,
            "aliases": anime.aliases,
        },
    });
    match value {
        Value::Object(o) => o,
        _ => Data::new(),
    }
}

/// 本机的追番（草稿不算）；`only` 限定一部
async fn local_follows(db: &mut SqliteConnection, only: Option<i64>) -> AppResult<HashMap<i64, (Subscription, Data)>> {
    let subs: Vec<Subscription> = sqlx::query_as("SELECT * FROM subscription WHERE draft = 0 AND anime_id > 0 AND (? IS NULL OR anime_id = ?)")
        .bind(only)
        .bind(only)
        .fetch_all(&mut *db)
        .await?;
    let animes: Vec<AnimeInfo> = sqlx::query_as(
        "SELECT a.id, a.name, a.name_cn, a.cover, a.air_date, a.air_weekday, a.eps, a.score, a.platform, a.aliases
         FROM anime a JOIN subscription s ON s.anime_id = a.id WHERE ? IS NULL OR a.id = ?",
    )
    .bind(only)
    .bind(only)
    .fetch_all(db)
    .await?;
    let animes: HashMap<i64, AnimeInfo> = animes.into_iter().map(|a| (a.id, a)).collect();
    Ok(subs
        .into_iter()
        .filter_map(|s| {
            let data = follow_data(&s, animes.get(&s.anime_id)?);
            Some((s.anime_id, (s, data)))
        })
        .collect())
}

/// 要处理的追番：云端有没合并的改动，或本机与上次合并后不同
async fn dirty_follows(db: &SqlitePool) -> AppResult<Vec<i64>> {
    let mut conn = db.acquire().await?;
    let locals = local_follows(&mut conn, None).await?;
    let rows: Vec<Row> = sqlx::query_as(sqlx::AssertSqlSafe(format!("{ROW} WHERE kind = 'follow'")))
        .fetch_all(&mut *conn)
        .await?;
    let known: HashSet<i64> = rows.iter().map(|r| r.subject_id).collect();
    let mut ids: Vec<i64> = locals.keys().filter(|id| !known.contains(id)).copied().collect();
    for r in rows {
        let base = r.base.as_deref().map(object);
        let clean = r.rev == r.merged_rev
            && match (locals.get(&r.subject_id), base) {
                (Some((_, l)), Some(Some(b))) => merge::same_follow(l, &b),
                (None, Some(None)) => true,
                _ => false,
            };
        if !clean {
            ids.push(r.subject_id);
        }
    }
    ids.sort_unstable();
    Ok(ids)
}

async fn merge_follows(host: &Host, changed: &mut Changed<'_>) -> AppResult<Vec<Push>> {
    let ids = dirty_follows(&host.db).await?;
    if ids.is_empty() {
        return Ok(Vec::new());
    }
    // 与刷新、整理、取消追番互斥；加锁顺序与 `commands::subscription::unsubscribe` 一致
    let _effects = host.gate.effects.read().await;
    let _downloads = host.download_cleanup_lock.lock().await;
    let _refresh = host.refresh_lock.lock().await;
    let mut pushes = Vec::new();
    for id in ids {
        if let Some(p) = merge_follow(host, id, changed).await? {
            pushes.push(p);
        }
    }
    Ok(pushes)
}

async fn merge_follow(host: &Host, id: i64, changed: &mut Changed<'_>) -> AppResult<Option<Push>> {
    let mut tx = host.db.begin_with("BEGIN IMMEDIATE").await?;
    let local = local_follows(&mut tx, Some(id)).await?.remove(&id);
    let row: Option<Row> = sqlx::query_as(sqlx::AssertSqlSafe(format!("{ROW} WHERE kind = 'follow' AND subject_id = ?")))
        .bind(id)
        .fetch_optional(&mut *tx)
        .await?;
    let remote = row.as_ref().and_then(|r| object(&r.remote));
    let base = row.as_ref().and_then(|r| r.base.as_deref()).map(object);
    let base = match &base {
        None => Base::Never,
        Some(None) => Base::Deleted,
        Some(Some(b)) => Base::Kept(b),
    };
    let base_rev = row.as_ref().map_or(0, |r| r.rev);
    let push = |data: Value, base: Value| Push {
        kind: "follow",
        subject_id: id,
        episode_key: String::new(),
        base_rev,
        data,
        base,
        mark: None,
    };
    match merge::follow(local.as_ref().map(|(_, d)| d), base, remote.as_ref()) {
        Follow::None => {
            if let Some((sub, _)) = &local {
                tx.commit().await?;
                // 别处取消了追番：这里只解除追番，已下载的文件和观看记录都留着
                unsubscribe_only(host, &SubscriptionService::live(host), sub.id, id, false, std::path::Path::new("")).await?;
                changed.follows = true;
                tx = host.db.begin_with("BEGIN IMMEDIATE").await?;
            }
            if remote.is_some() {
                // 对照先留着：提交成功之前都认得出是本机取消的
                sqlx::query("UPDATE cloud_sync_item SET merged_rev = rev WHERE kind = 'follow' AND subject_id = ?")
                    .bind(id)
                    .execute(&mut *tx)
                    .await?;
                tx.commit().await?;
                return Ok(Some(push(Value::Null, Value::Null)));
            }
            set_follow_base(&mut tx, id, &Value::Null).await?;
            tx.commit().await?;
            Ok(None)
        }
        Follow::Keep {
            mut data,
            push: needed,
            local_groups,
        } => {
            let mut applied = None;
            let current = match &local {
                Some((_, d)) if merge::same_settings(d, &data) => d.clone(),
                _ => {
                    applied = Some(apply_follow(&mut tx, id, local.as_ref().map(|(s, _)| s), &data).await?);
                    local_follows(&mut tx, Some(id)).await?.remove(&id).ok_or(AppError::NotFound)?.1
                }
            };
            if let Some(r) = &remote {
                let next = merge::next_base(&current, base, r, &local_groups);
                set_follow_base(&mut tx, id, &Value::Object(next)).await?;
            }
            tx.commit().await?;
            if let Some(applied) = applied {
                changed.follows = true;
                finish_apply(host, applied, changed).await;
            }
            if !needed {
                return Ok(None);
            }
            // 随手带上最新的番剧资料；追番时间沿用最早记下的
            if let Some(a) = current.get(merge::ANIME) {
                data.insert(merge::ANIME.into(), a.clone());
            }
            if merge::field(&data, merge::FOLLOWED_AT).is_null() {
                data.insert(merge::FOLLOWED_AT.into(), merge::field(&current, merge::FOLLOWED_AT));
            }
            Ok(Some(push(Value::Object(data), Value::Object(current))))
        }
    }
}

async fn set_follow_base(db: &mut SqliteConnection, id: i64, base: &Value) -> AppResult<()> {
    sqlx::query("UPDATE cloud_sync_item SET merged_rev = rev, base = ? WHERE kind = 'follow' AND subject_id = ?")
        .bind(base.to_string())
        .bind(id)
        .execute(db)
        .await?;
    Ok(())
}

/// 应用到本机之后、事务外要补做的事
struct Applied {
    sub: i64,
    selection: bool,
    offset_changed: bool,
    delta: i64,
}

async fn finish_apply(host: &Host, a: Applied, changed: &mut Changed<'_>) {
    let svc = SubscriptionService::live(host);
    if a.offset_changed {
        let library_dir = host.settings.read().await.storage.library_dir.clone();
        let done = async {
            svc.reparse(&svc.get(a.sub).await?).await?;
            svc.relabel_library(a.sub, a.delta, &library_dir).await
        };
        match done.await {
            Ok(moved) => changed.progress |= moved,
            Err(e) => tracing::warn!(id = a.sub, error = %e, "同步集数偏移后整理失败"),
        }
    }
    if a.selection {
        changed.reselect.insert(a.sub);
    }
}

fn text(data: &Data, key: &str, max: usize) -> Option<String> {
    merge::field(data, key)
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty() && s.chars().count() <= max)
        .map(str::to_owned)
}

/// 云端内容写进本机的追番。每个字段都按本机的规则校验，不合规的按没设置处理。
/// 新追的番先标成「待确认下载」
async fn apply_follow(db: &mut SqliteConnection, id: i64, existing: Option<&Subscription>, data: &Data) -> AppResult<Applied> {
    let info = data.get(merge::ANIME).cloned().unwrap_or_default();
    let words = |key| text(data, key, 4000).filter(|w| rules::parse_words(w).is_ok()).unwrap_or_default();
    let stamp = |key| text(data, key, 40).filter(|t| parse_time(t).is_some());
    let archived_at = stamp("archivedAt").filter(|_| merge::field(data, "status") != json!("active"));
    let status = if merge::field(data, "status") == json!("active") {
        "active"
    } else {
        "paused"
    };
    let group = text(data, "groupName", 100);
    let pinned = text(data, "pinnedVersion", 100)
        .filter(|_| group.is_some())
        .and_then(|v| rules::VersionPin::parse(&v))
        .map(|v| v.key());
    let resolution = text(data, "resolution", 20).filter(|r| matches!(r.as_str(), "2160p" | "1080p" | "720p" | "any"));
    let subtitle = text(data, "subtitle", 20).filter(|s| matches!(s.as_str(), "zh-Hans" | "zh-Hant" | "any"));
    let downgrade = parse_tiers(&text(data, "acceptedDowngrade", 200).unwrap_or_default()).map_or_else(|_| String::new(), |t| join_tiers(&t));
    let start = merge::field(data, "startEpisode").as_i64().filter(|n| (2..=MAX_EPISODE).contains(n));
    let skipped = episode_set(&text(data, "skippedEpisodes", 4000).unwrap_or_default()).map_or_else(|_| String::new(), |s| format_episode_set(&s));
    let confirmed = merge::field(data, "rangeConfirmed") == json!(true);
    let offset = merge::field(data, "episodeOffset").as_i64().filter(|o| (0..=2000).contains(o));
    let display = ["nameCn", "name"]
        .iter()
        .find_map(|k| info[*k].as_str().map(str::trim).filter(|s| !s.is_empty()));
    let keyword = text(data, "keyword", 100)
        .or_else(|| existing.map(|s| s.keyword.clone()))
        .or_else(|| display.map(|s| s.chars().take(100).collect()))
        .unwrap_or_else(|| id.to_string());

    let sub = match existing {
        Some(s) => s.id,
        None => {
            insert_anime(db, id, &info, &keyword).await?;
            // 正开着选组弹窗的草稿直接转正；待确认下载的标记一并写上，别的流程看不到中间状态
            sqlx::query_scalar(
                "INSERT INTO subscription (anime_id, keyword, created_at, download_hold) VALUES (?, ?, COALESCE(?, CURRENT_TIMESTAMP), 1)
                 ON CONFLICT(anime_id) DO UPDATE SET draft = 0, created_at = excluded.created_at, download_hold = 1 RETURNING id",
            )
            .bind(id)
            .bind(&keyword)
            .bind(stamp(merge::FOLLOWED_AT))
            .fetch_one(&mut *db)
            .await?
        }
    };
    let eps: Option<i64> = sqlx::query_scalar("SELECT eps FROM anime WHERE id = ?").bind(id).fetch_one(&mut *db).await?;
    // 长番的下载范围是在别的设备上确认的：在这台设备上放开之前也要用户点头
    // 别处把起始集调前、少跳几集时也一样：不在用户不知情时多下
    let opened = existing.is_some_and(|s| (confirmed && !policy::range_allows_auto(s.range_confirmed, eps)) || widened(s, start, &skipped));
    sqlx::query(
        "UPDATE subscription SET status = ?, archived_at = ?, group_name = ?, pinned_version = ?, resolution = ?, subtitle = ?, accepted_downgrade = ?,
           start_episode = ?, skipped_episodes = ?, range_confirmed = ?, include_words = ?, exclude_words = ?, include_any = ?,
           feed_url = CASE WHEN keyword = ? THEN feed_url END, keyword = ?, episode_offset = ?, download_hold = MAX(download_hold, ?) WHERE id = ?",
    )
    .bind(status)
    .bind(&archived_at)
    .bind(&group)
    .bind(&pinned)
    .bind(&resolution)
    .bind(&subtitle)
    .bind(&downgrade)
    .bind(start)
    .bind(&skipped)
    .bind(confirmed)
    .bind(words("includeWords"))
    .bind(words("excludeWords"))
    .bind(merge::field(data, "includeAny") == json!(true))
    .bind(&keyword)
    .bind(&keyword)
    .bind(offset)
    .bind(opened)
    .bind(sub)
    .execute(&mut *db)
    .await?;
    let before = existing.map(Subscription::effective_offset);
    let offset_changed = existing.is_some_and(|s| s.episode_offset != offset);
    if offset_changed {
        SubscriptionService::invalidate_numbering(db, sub).await?;
    }
    let after: Subscription = sqlx::query_as("SELECT * FROM subscription WHERE id = ?").bind(sub).fetch_one(db).await?;
    Ok(Applied {
        sub,
        selection: existing.is_some(),
        offset_changed,
        delta: before.flatten().zip(after.effective_offset()).map_or(0, |(b, a)| a - b),
    })
}

/// 换成新的范围后，会不会多出原来不下载的集
fn widened(old: &Subscription, start: Option<i64>, skipped: &str) -> bool {
    let set = |s: &str| episode_set(s).unwrap_or_default();
    let (from, was) = (start.unwrap_or(1), old.start_episode.unwrap_or(1));
    let (skipped, local) = (set(skipped), set(&old.local_skipped));
    (from..was)
        .chain(set(&old.skipped_episodes))
        .any(|ep| ep >= from && !skipped.contains(&ep) && !local.contains(&ep))
}

/// 本机还没有这部番时，用随追番带来的资料建一条，不用逐部去问 Bangumi；已有的不动
async fn insert_anime(db: &mut SqliteConnection, id: i64, info: &Value, fallback: &str) -> AppResult<()> {
    let short = |key: &str| info[key].as_str().map(str::trim).filter(|s| !s.is_empty() && s.chars().count() <= 300);
    sqlx::query(
        "INSERT INTO anime (id, name, name_cn, cover, air_date, air_weekday, eps, score, platform, aliases) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?) ON CONFLICT(id) DO NOTHING",
    )
    .bind(id)
    .bind(short("name").unwrap_or(fallback))
    .bind(short("nameCn").unwrap_or_default())
    .bind(short("cover").filter(|c| c.starts_with("https://") || c.starts_with("http://")))
    .bind(short("airDate"))
    .bind(info["airWeekday"].as_i64().filter(|w| (0..=7).contains(w)))
    .bind(info["eps"].as_i64().filter(|e| (0..=10_000).contains(e)))
    .bind(info["score"].as_f64())
    .bind(short("platform"))
    // 确认资源属于这部番时要用；正常追番是打开详情页时记下的
    .bind(info["aliases"].as_str().filter(|s| s.chars().count() <= 2000).unwrap_or_default())
    .execute(db)
    .await?;
    Ok(())
}

// ---------- 进度 ----------

/// 本机进度的写入标记：任何写入都会改变序号或时间
const MARK: &str = "p.seq || '|' || p.updated_at";

async fn dirty_progress(db: &SqlitePool) -> AppResult<Vec<(i64, EpisodeKey)>> {
    let rows: Vec<(i64, String)> = sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "SELECT p.anime_id, p.episode_key FROM episode_progress p
           LEFT JOIN cloud_sync_item c ON c.kind = 'progress' AND c.subject_id = p.anime_id AND c.episode_key = p.episode_key
         WHERE p.anime_id > 0 AND CASE WHEN c.rev IS NULL THEN p.finished = 1 OR p.position > 0 ELSE c.local_mark IS NOT {MARK} END
         UNION SELECT subject_id, episode_key FROM cloud_sync_item WHERE kind = 'progress' AND rev <> merged_rev"
    )))
    .fetch_all(db)
    .await?;
    // 旧版本留下的不规范的键不同步
    Ok(rows
        .into_iter()
        .filter_map(|(id, key)| Some((id, EpisodeKey::parse(&key).ok().filter(|k| k.to_string() == key)?)))
        .collect())
}

async fn merge_progress(db: &SqlitePool, changed: &mut Changed<'_>) -> AppResult<Vec<Push>> {
    let keys = dirty_progress(db).await?;
    let mut pushes = Vec::new();
    // 分批提交事务：第一次同步可能有几千集，不长时间占着写锁挡住播放保存进度
    for chunk in keys.chunks(200) {
        let mut tx = db.begin_with("BEGIN IMMEDIATE").await?;
        for (id, key) in chunk {
            pushes.extend(merge_episode(&mut tx, *id, key, changed).await?);
        }
        tx.commit().await?;
    }
    Ok(pushes)
}

type LocalProgress = (f64, Option<f64>, bool, String, String);

async fn local_progress(db: &mut SqliteConnection, id: i64, key: &str) -> AppResult<Option<(Progress, String)>> {
    let row: Option<LocalProgress> = sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "SELECT position, duration, finished, updated_at, {MARK} FROM episode_progress p WHERE anime_id = ? AND episode_key = ?"
    )))
    .bind(id)
    .bind(key)
    .fetch_optional(db)
    .await?;
    Ok(row.map(|(position, duration, finished, updated_at, mark)| {
        let p = Progress {
            position,
            duration,
            finished,
            updated_at: parse_time(&updated_at).unwrap_or(0),
        };
        (p, mark)
    }))
}

async fn merge_episode(tx: &mut SqliteConnection, id: i64, key: &EpisodeKey, changed: &mut Changed<'_>) -> AppResult<Option<Push>> {
    let name = key.to_string();
    let now = chrono::Utc::now().timestamp_millis();
    let local = local_progress(tx, id, &name).await?;
    let row: Option<Row> = sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "{ROW} WHERE kind = 'progress' AND subject_id = ? AND episode_key = ?"
    )))
    .bind(id)
    .bind(&name)
    .fetch_optional(&mut *tx)
    .await?;
    let remote_data = row.as_ref().and_then(|r| object(&r.remote));
    let remote = remote_data
        .clone()
        .and_then(|d| serde_json::from_value::<Progress>(Value::Object(d)).ok())
        .map(|p| p.sanitized(now));
    // 上次合并时云端的「已看」
    let base = row.as_ref().and_then(|r| r.base.as_deref()).and_then(|b| serde_json::from_str::<bool>(b).ok());
    // 合并过之后只有一边变过，就用变过的那边：两台设备的时钟有偏差时，比时间会把新位置改回旧的
    let known = row.as_ref().filter(|_| base.is_some());
    let remote_kept = known.is_some_and(|r| r.rev == r.merged_rev);
    let local_kept = |mark: &str| known.is_some_and(|r| r.local_mark.as_deref() == Some(mark));
    let merged = match (&local, &remote) {
        (Some((l, _)), Some(_)) if remote_kept => l.clone(),
        (Some((l, mark)), Some(r)) if local_kept(mark) => Progress {
            duration: r.duration.or(l.duration.filter(|_| !r.is_reset())),
            ..r.clone()
        },
        (Some((l, _)), Some(r)) => merge::progress(l, base, r),
        (Some((l, _)), None) => l.clone(),
        (None, Some(r)) => r.clone(),
        (None, None) => {
            // 云端内容读不懂：记作已处理，不反复来比
            sqlx::query("UPDATE cloud_sync_item SET merged_rev = rev WHERE kind = 'progress' AND subject_id = ? AND episode_key = ?")
                .bind(id)
                .bind(&name)
                .execute(tx)
                .await?;
            return Ok(None);
        }
    };
    let mut mark = local.as_ref().map(|(_, m)| m.clone());
    if !local.as_ref().is_some_and(|(l, _)| l.same(&merged)) {
        let p = progress::Progress {
            position: merged.position,
            duration: merged.duration,
            finished: merged.finished,
            updated_at: format_time(merged.updated_at),
        };
        progress::apply_synced(tx, id, key, &p).await?;
        changed.progress = true;
        mark = local_progress(tx, id, &name).await?.map(|(_, m)| m);
    }
    let needed = !remote.as_ref().is_some_and(|r| r.same(&merged));
    if let (Some(_), Some(r)) = (&row, &remote) {
        // 还要提交时不记标记：没交成功的话下次还会再比
        sqlx::query("UPDATE cloud_sync_item SET merged_rev = rev, base = ?, local_mark = ? WHERE kind = 'progress' AND subject_id = ? AND episode_key = ?")
            .bind(json!(r.finished).to_string())
            .bind(mark.as_ref().filter(|_| !needed))
            .bind(id)
            .bind(&name)
            .execute(&mut *tx)
            .await?;
    }
    if !needed {
        return Ok(None);
    }
    // 保留新版本才有的字段
    let mut data = remote_data.unwrap_or_default();
    if let Value::Object(fields) = serde_json::to_value(&merged)? {
        data.extend(fields);
    }
    Ok(Some(Push {
        kind: "progress",
        subject_id: id,
        episode_key: name,
        base_rev: row.map_or(0, |r| r.rev),
        data: Value::Object(data),
        base: json!(merged.finished),
        mark,
    }))
}

/// SQLite 里的 UTC 时间（可能带小数秒）→ Unix 毫秒
fn parse_time(s: &str) -> Option<i64> {
    chrono::NaiveDateTime::parse_from_str(s, "%Y-%m-%d %H:%M:%S%.f")
        .ok()
        .map(|t| t.and_utc().timestamp_millis())
}

fn format_time(ms: i64) -> String {
    chrono::DateTime::from_timestamp_millis(ms)
        .unwrap_or_default()
        .format("%Y-%m-%d %H:%M:%S%.9f")
        .to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cloud::AccountView;
    use crate::commands::subscription as subs;
    use std::sync::{Arc, Mutex};

    /// 内存里的同步服务端，规则与正式服务端一致：只接受见过最新版本的提交
    #[derive(Default)]
    struct Server {
        generation: u32,
        rev: i64,
        items: std::collections::BTreeMap<(String, i64, String), (i64, Value)>,
        pushes: usize,
        /// 下一次提交照常保存，但回应丢失
        lose_reply: bool,
        /// 下一次提交之前，先由「别的设备」写入这条
        race: Option<(String, i64, String, Value)>,
    }

    impl Server {
        fn put(&mut self, key: (String, i64, String), data: Value) -> i64 {
            self.rev += 1;
            self.items.insert(key, (self.rev, data));
            self.rev
        }

        fn item(&self, key: &(String, i64, String)) -> Value {
            let (rev, data) = &self.items[key];
            json!({ "kind": key.0, "subjectId": key.1, "episodeKey": key.2, "rev": rev, "data": data })
        }

        fn pull(&self, since: i64) -> Value {
            // 每页只给两条，顺带测分页
            let mut items: Vec<_> = self.items.iter().filter(|(_, (rev, _))| *rev > since).collect();
            items.sort_by_key(|(_, (rev, _))| *rev);
            let more = items.len() > 2;
            items.truncate(2);
            let next = if more { items[1].1.0 } else { self.rev };
            let items: Vec<Value> = items.iter().map(|(k, _)| self.item(k)).collect();
            json!({ "generation": self.generation.to_string(), "rev": self.rev, "next": next, "more": more, "items": items })
        }

        fn push(&mut self, body: &Value) -> Value {
            self.pushes += 1;
            if let Some((kind, id, key, data)) = self.race.take() {
                self.put((kind, id, key), data);
            }
            let prev = self.rev;
            let mut results = Vec::new();
            for c in body["items"].as_array().unwrap() {
                let key = (
                    c["kind"].as_str().unwrap().to_owned(),
                    c["subjectId"].as_i64().unwrap(),
                    c["episodeKey"].as_str().unwrap().to_owned(),
                );
                let current = self.items.get(&key).cloned();
                results.push(match current {
                    _ if c["data"].to_string().contains("too long") => json!({ "status": "rejected", "code": "invalid_data" }),
                    Some((rev, data)) if data == c["data"] => json!({ "status": "ok", "rev": rev }),
                    Some((rev, _)) if rev != c["baseRev"].as_i64().unwrap() => json!({ "status": "conflict", "item": self.item(&key) }),
                    _ => json!({ "status": "ok", "rev": self.put(key, c["data"].clone()) }),
                });
            }
            json!({ "generation": self.generation.to_string(), "prevRev": prev, "rev": self.rev, "results": results })
        }

        fn follow(&self, id: i64) -> &Value {
            &self.items[&("follow".to_owned(), id, String::new())].1
        }

        fn progress(&self, id: i64, key: &str) -> &Value {
            &self.items[&("progress".to_owned(), id, key.to_owned())].1
        }
    }

    async fn serve(server: Arc<Mutex<Server>>) -> String {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            while let Ok((mut sock, _)) = listener.accept().await {
                let server = server.clone();
                tokio::spawn(async move {
                    let mut buf = Vec::new();
                    let (head, body) = loop {
                        let mut chunk = [0u8; 16 * 1024];
                        let n = sock.read(&mut chunk).await.unwrap_or(0);
                        buf.extend_from_slice(&chunk[..n]);
                        let text = String::from_utf8_lossy(&buf).into_owned();
                        if let Some((head, body)) = text.split_once("\r\n\r\n") {
                            let want: usize = head
                                .lines()
                                .find_map(|l| l.to_ascii_lowercase().strip_prefix("content-length:").map(|v| v.trim().parse().unwrap()))
                                .unwrap_or(0);
                            if body.len() >= want {
                                break (head.to_owned(), body.to_owned());
                            }
                        }
                        if n == 0 {
                            return;
                        }
                    };
                    let reply = {
                        let mut s = server.lock().unwrap();
                        if head.starts_with("POST /v1/devices") {
                            json!({ "deviceId": "d", "token": "t" })
                        } else if let Some(rest) = head.strip_prefix("GET /v1/sync?since=") {
                            s.pull(rest.split(' ').next().unwrap().parse().unwrap())
                        } else {
                            let reply = s.push(&serde_json::from_str(&body).unwrap());
                            if std::mem::take(&mut s.lose_reply) {
                                return;
                            }
                            reply
                        }
                    }
                    .to_string();
                    let resp = format!(
                        "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{reply}",
                        reply.len()
                    );
                    let _ = sock.write_all(resp.as_bytes()).await;
                });
            }
        });
        format!("http://{addr}")
    }

    struct Device {
        host: Host,
        _dir: tempfile::TempDir,
    }

    impl Device {
        async fn new() -> Self {
            let dir = tempfile::tempdir().unwrap();
            let host = subs::tests::host(dir.path()).await;
            Self { host, _dir: dir }
        }

        async fn sync(&self, base: &str) -> AppResult<()> {
            self.sync_as(base, "a@b.com").await
        }

        async fn sync_as(&self, base: &str, email: &str) -> AppResult<()> {
            let session = Session {
                token: "s".into(),
                user: AccountView {
                    email: email.into(),
                    display_name: "番友".into(),
                },
            };
            run(&self.host, base, &session, true).await
        }

        async fn sql(&self, sql: &'static str) {
            sqlx::raw_sql(sql).execute(&self.host.db).await.unwrap();
        }

        async fn add(&self, id: i64) {
            sqlx::query("INSERT INTO anime (id, name, name_cn, eps, air_date) VALUES (?, 'n', '番', 12, '2020-01-01')")
                .bind(id)
                .execute(&self.host.db)
                .await
                .unwrap();
            sqlx::query("INSERT INTO subscription (anime_id, keyword) VALUES (?, '番')")
                .bind(id)
                .execute(&self.host.db)
                .await
                .unwrap();
        }

        async fn sub(&self, id: i64) -> Option<Subscription> {
            sqlx::query_as("SELECT * FROM subscription WHERE anime_id = ? AND draft = 0")
                .bind(id)
                .fetch_optional(&self.host.db)
                .await
                .unwrap()
        }

        async fn progress(&self, id: i64, key: &str) -> Option<progress::Progress> {
            progress::of_anime(&self.host.db, id).await.unwrap().remove(key)
        }

        async fn play(&self, id: i64, ep: i64, position: f64, ended: bool) {
            progress::save(&self.host.db, id, &EpisodeKey::main(ep), position, Some(1400.0), ended, progress::host_seq())
                .await
                .unwrap();
        }
    }

    async fn setup() -> (Arc<Mutex<Server>>, String, Device, Device) {
        let server = Arc::new(Mutex::new(Server::default()));
        let base = serve(server.clone()).await;
        (server, base, Device::new().await, Device::new().await)
    }

    #[tokio::test]
    async fn new_device_inherits_follows_and_progress_but_holds_downloads() {
        let (server, base, a, b) = setup().await;
        a.add(1).await;
        a.add(2).await;
        a.sql(
            "UPDATE subscription SET status = 'paused', archived_at = '2026-01-02 03:04:05', group_name = '甲', start_episode = 3, created_at = '2025-01-01 00:00:00',
               custom_feed_url = 'https://x.example.invalid/rss?token=secret' WHERE anime_id = 1",
        )
        .await;
        a.play(1, 3, 600.0, false).await;
        a.play(1, 4, 0.0, true).await;
        // 没追的番也同步进度
        a.play(9, 1, 100.0, false).await;
        a.sync(&base).await.unwrap();
        let sent = serde_json::to_string(&server.lock().unwrap().items.values().map(|v| &v.1).collect::<Vec<_>>()).unwrap();
        assert!(!sent.contains("secret"), "自定义 RSS 的地址不上传");

        b.sync(&base).await.unwrap();
        let s = b.sub(1).await.unwrap();
        assert_eq!((s.status.as_str(), s.group_name.as_deref(), s.start_episode), ("paused", Some("甲"), Some(3)));
        assert_eq!(
            (s.archived_at.as_deref(), s.created_at.as_str()),
            (Some("2026-01-02 03:04:05"), "2025-01-01 00:00:00")
        );
        assert!(s.download_hold && b.sub(2).await.unwrap().download_hold, "新设备先不下载");
        assert!(!a.sub(1).await.unwrap().download_hold);
        assert!(!SubscriptionService::live(&b.host).range_allows_auto(s.id).await.unwrap());
        let (was, now) = (a.progress(1, "ep:3").await.unwrap(), b.progress(1, "ep:3").await.unwrap());
        assert_eq!((now.position, now.duration), (600.0, Some(1400.0)));
        assert_eq!(
            parse_time(&now.updated_at),
            parse_time(&was.updated_at),
            "保留原来的观看时间，继续观看的顺序一致"
        );
        assert!(b.progress(1, "ep:4").await.unwrap().finished);
        assert_eq!(b.progress(9, "ep:1").await.unwrap().position, 100.0);

        // 没有改动时不再提交
        let pushes = server.lock().unwrap().pushes;
        for d in [&a, &b, &a] {
            d.sync(&base).await.unwrap();
            assert!(!has_local_changes(&d.host.db).await.unwrap());
        }
        assert_eq!(server.lock().unwrap().pushes, pushes);

        // 确认下载：只列出追番中的，看过的可以略过
        let plan = subs::get_held_downloads(&b.host).await.unwrap();
        assert_eq!(plan.items.iter().map(|i| (i.anime_id, i.episodes)).collect::<Vec<_>>(), [(2, Some(12))]);
        assert!(plan.storage_ready && plan.download_free.is_some());
        b.play(2, 1, 0.0, true).await;
        let plan = subs::get_held_downloads(&b.host).await.unwrap();
        assert_eq!((plan.items[0].episodes, plan.items[0].unwatched), (Some(12), Some(11)));
        subs::start_held_downloads(&b.host, vec![plan.items[0].id], true).await.unwrap();
        let s = b.sub(2).await.unwrap();
        assert!(!s.download_hold && s.local_skipped == "1");
        b.sync(&base).await.unwrap();
        assert_eq!(server.lock().unwrap().follow(2)["skippedEpisodes"], "", "略过已看的集只属于这台设备");
    }

    #[tokio::test]
    async fn edits_from_both_devices_merge_and_unfollow_spreads() {
        let (server, base, a, b) = setup().await;
        a.add(1).await;
        a.sync(&base).await.unwrap();
        b.sync(&base).await.unwrap();
        // 两台各改一处，都保留
        a.sql("UPDATE subscription SET group_name = '甲'").await;
        b.sql("UPDATE subscription SET status = 'paused'").await;
        a.sync(&base).await.unwrap();
        b.sync(&base).await.unwrap();
        a.sync(&base).await.unwrap();
        for d in [&a, &b] {
            let s = d.sub(1).await.unwrap();
            assert_eq!((s.status.as_str(), s.group_name.as_deref()), ("paused", Some("甲")));
        }
        // 提交时撞上别的设备刚写入的：合并后再交，都不丢
        let mut theirs = server.lock().unwrap().follow(1).clone();
        theirs["keyword"] = json!("别名");
        server.lock().unwrap().race = Some(("follow".into(), 1, String::new(), theirs));
        a.sql("UPDATE subscription SET start_episode = 5").await;
        a.sync(&base).await.unwrap();
        let s = a.sub(1).await.unwrap();
        assert_eq!((s.keyword.as_str(), s.start_episode), ("别名", Some(5)));
        assert_eq!(server.lock().unwrap().follow(1)["startEpisode"], 5);

        // 取消追番传到别的设备，只解除追番，文件与进度留着；同时在别处改过设置也以取消为准
        b.sync(&base).await.unwrap();
        b.sql("INSERT INTO media_file (id, anime_id, title, episode, path, size, source) VALUES (1, 1, 't', 1, '/l/1.mkv', 1, 'scan')")
            .await;
        b.play(1, 1, 300.0, false).await;
        a.sql("DELETE FROM subscription").await;
        b.sql("UPDATE subscription SET group_name = '乙'").await;
        a.sync(&base).await.unwrap();
        b.sync(&base).await.unwrap();
        assert!(b.sub(1).await.is_none() && server.lock().unwrap().follow(1).is_null());
        let files: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM media_file").fetch_one(&b.host.db).await.unwrap();
        assert_eq!((files, b.progress(1, "ep:1").await.unwrap().position), (1, 300.0));
        // 再追一次又回来
        b.sql("INSERT INTO subscription (anime_id, keyword) VALUES (1, '番')").await;
        b.sync(&base).await.unwrap();
        a.sync(&base).await.unwrap();
        assert!(a.sub(1).await.is_some());
    }

    #[tokio::test]
    async fn progress_follows_the_latest_and_unwatched_is_respected() {
        let (server, base, a, b) = setup().await;
        a.play(1, 1, 0.0, true).await;
        a.sync(&base).await.unwrap();
        b.sql(
            "INSERT INTO anime (id, name) VALUES (1, 'n');
             INSERT INTO media_file (id, anime_id, title, episode, path, size, source) VALUES (1, 1, 't', 1, '/l/1.mkv', 1, 'scan')",
        )
        .await;
        b.sync(&base).await.unwrap();
        let media = || async {
            sqlx::query_as::<_, (f64, bool, bool)>("SELECT position, finished, reset FROM playback_history WHERE media_file_id = 1")
                .fetch_one(&b.host.db)
                .await
                .unwrap()
        };
        assert_eq!(media().await, (0.0, true, false), "本地文件一起变成已看");
        progress::set_watched(&a.host.db, 1, &[EpisodeKey::main(1)], false, progress::host_seq())
            .await
            .unwrap();
        a.sync(&base).await.unwrap();
        b.sync(&base).await.unwrap();
        assert!(!b.progress(1, "ep:1").await.unwrap().finished);
        assert_eq!(media().await, (0.0, false, true));
        b.play(1, 1, 200.0, false).await;
        b.sync(&base).await.unwrap();
        a.sync(&base).await.unwrap();
        assert_eq!(a.progress(1, "ep:1").await.unwrap().position, 200.0);

        // 回应丢了：下次照常接上，不重复、不回退
        a.play(1, 1, 400.0, false).await;
        server.lock().unwrap().lose_reply = true;
        assert!(a.sync(&base).await.is_err());
        a.play(1, 1, 450.0, false).await;
        a.sync(&base).await.unwrap();
        assert_eq!(a.progress(1, "ep:1").await.unwrap().position, 450.0);
        assert_eq!(server.lock().unwrap().progress(1, "ep:1")["position"], 450.0);
    }

    #[tokio::test]
    async fn restored_server_backup_and_account_change_never_lose_local_data() {
        let (server, base, a, _) = setup().await;
        a.add(1).await;
        a.add(2).await;
        a.play(1, 1, 60.0, false).await;
        a.sync(&base).await.unwrap();
        {
            // 云端恢复到旧备份：少了一部，另一部记着「已取消」
            let mut s = server.lock().unwrap();
            s.generation = 7;
            s.rev = 1;
            s.items.clear();
            s.items.insert(("follow".into(), 2, String::new()), (1, Value::Null));
        }
        a.sync(&base).await.unwrap();
        assert!(a.sub(1).await.is_some() && a.sub(2).await.is_some());
        assert_eq!(server.lock().unwrap().items.len(), 3, "本机的都补交回去");

        // 换了账号：先不同步，用户同意合并后才上传
        let pushes = server.lock().unwrap().pushes;
        assert_eq!(bound_state(&a.host.db, &base, "c@d.com").await.unwrap().unwrap_err(), "a@b.com");
        a.sync_as(&base, "c@d.com").await.unwrap();
        assert_eq!(server.lock().unwrap().pushes, pushes);
        *server.lock().unwrap() = Server::default();
        adopt_at(&a.host, &base, "c@d.com").await.unwrap();
        a.sync_as(&base, "c@d.com").await.unwrap();
        assert_eq!(server.lock().unwrap().items.len(), 3);
        assert!(bound_state(&a.host.db, &base, "a@b.com").await.unwrap().is_err());
    }

    #[tokio::test]
    async fn untrusted_cloud_content_is_validated_and_long_range_waits() {
        let (server, base, a, _) = setup().await;
        a.sql("INSERT INTO anime (id, name, eps) VALUES (5, 'long', 100); INSERT INTO subscription (anime_id, keyword, range_confirmed) VALUES (5, 'long', 0)")
            .await;
        a.sync(&base).await.unwrap();
        {
            let mut s = server.lock().unwrap();
            s.put(
                ("follow".into(), 3, String::new()),
                json!({"status": "??", "resolution": "8k", "includeWords": "/(/", "startEpisode": -4, "skippedEpisodes": "x", "pinnedVersion": "a",
                    "anime": {"name": "三", "cover": "javascript:1", "eps": -1}}),
            );
            s.put(("follow".into(), 4, String::new()), json!("bad"));
            s.put(("future".into(), 4, String::new()), json!({}));
            s.put(
                ("progress".into(), 3, "ep:1".into()),
                json!({"position": 1e300, "finished": true, "updatedAt": 9e15 as i64}),
            );
            s.put(("progress".into(), 3, "ep:2".into()), json!({"position": "x"}));
            let mut long = s.follow(5).clone();
            long["rangeConfirmed"] = json!(true);
            s.put(("follow".into(), 5, String::new()), long);
        }
        a.sync(&base).await.unwrap();
        let s = a.sub(3).await.unwrap();
        assert_eq!((s.status.as_str(), s.resolution, s.include_words.as_str()), ("paused", None, ""));
        assert_eq!((s.start_episode, s.skipped_episodes.as_str(), s.keyword.as_str()), (None, "", "三"));
        let (cover, eps): (Option<String>, Option<i64>) = sqlx::query_as("SELECT cover, eps FROM anime WHERE id = 3").fetch_one(&a.host.db).await.unwrap();
        assert_eq!((cover, eps), (None, None));
        assert!(a.sub(4).await.is_none());
        let p = a.progress(3, "ep:1").await.unwrap();
        assert!(p.finished && parse_time(&p.updated_at).unwrap() <= chrono::Utc::now().timestamp_millis());
        assert!(a.sub(5).await.unwrap().download_hold, "别处确认了长番范围，这台设备仍要点头");
        assert!(!has_local_changes(&a.host.db).await.unwrap(), "不合规的内容不会反复提交");
        assert_eq!(server.lock().unwrap().follow(3)["resolution"], "8k", "更新版本才认识的值不被抹掉");
    }

    /// 提交没送到云端：断在半路，本机只知道发过
    async fn remember_unsaved(d: &Device) {
        let pushes = merge_follows(
            &d.host,
            &mut Changed {
                host: &d.host,
                follows: false,
                progress: false,
                reselect: BTreeSet::new(),
            },
        )
        .await
        .unwrap();
        assert_eq!(pushes.len(), 1);
        remember_sent(&d.host.db, &pushes).await.unwrap();
    }

    /// 提交已被云端保存但回应丢了，下次同步前又改回去：以改回去的为准
    #[tokio::test]
    async fn undo_after_a_lost_reply_is_kept() {
        let (server, base, a, b) = setup().await;
        let lose = |d: &'static str| {
            let (server, a, base) = (&server, &a, &base);
            async move {
                a.sql(d).await;
                server.lock().unwrap().lose_reply = true;
                assert!(a.sync(base).await.is_err());
                assert!(has_local_changes(&a.host.db).await.unwrap(), "没弄清云端存没存，要接着同步");
            }
        };
        let settle = async || {
            for d in [&a, &b, &a] {
                d.sync(&base).await.unwrap();
                assert!(!has_local_changes(&d.host.db).await.unwrap());
            }
        };
        a.add(1).await;
        a.play(1, 1, 60.0, false).await;
        settle().await;

        lose("UPDATE subscription SET status = 'paused'").await;
        a.sql("UPDATE subscription SET status = 'active'").await;
        settle().await;
        assert_eq!(
            (a.sub(1).await.unwrap().status.as_str(), b.sub(1).await.unwrap().status.as_str()),
            ("active", "active")
        );

        // 云端存下之后，别的设备又接着改了另一处：两边的意思都保留
        lose("UPDATE subscription SET status = 'paused'").await;
        b.sync(&base).await.unwrap();
        b.sql("UPDATE subscription SET group_name = '甲'").await;
        b.sync(&base).await.unwrap();
        a.sql("UPDATE subscription SET status = 'active'").await;
        settle().await;
        for d in [&a, &b] {
            let s = d.sub(1).await.unwrap();
            assert_eq!((s.status.as_str(), s.group_name.as_deref()), ("active", Some("甲")));
        }

        // 云端存下之后别的设备改了同一处（改回去，或改成别的）：以后来的为准
        for (ours, theirs, group) in [
            ("UPDATE subscription SET status = 'paused'", "UPDATE subscription SET status = 'active'", "甲"),
            ("UPDATE subscription SET group_name = '乙'", "UPDATE subscription SET group_name = '丙'", "丙"),
        ] {
            lose(ours).await;
            b.sync(&base).await.unwrap();
            b.sql(theirs).await;
            b.sync(&base).await.unwrap();
            settle().await;
            for d in [&a, &b] {
                let s = d.sub(1).await.unwrap();
                assert_eq!((s.status.as_str(), s.group_name.as_deref()), ("active", Some(group)));
            }
        }

        // 其实没存下（别的设备抢先改了另一处）：我们的改动不能丢
        a.sql("UPDATE subscription SET status = 'paused'").await;
        remember_unsaved(&a).await;
        b.sql("UPDATE subscription SET group_name = '丁'").await;
        b.sync(&base).await.unwrap();
        settle().await;
        for d in [&a, &b] {
            let s = d.sub(1).await.unwrap();
            assert_eq!((s.status.as_str(), s.group_name.as_deref()), ("paused", Some("丁")));
        }

        a.sql("UPDATE subscription SET status = 'active'").await;
        settle().await;
        a.sql("UPDATE subscription SET status = 'paused'").await;
        remember_unsaved(&a).await;
        b.sql("UPDATE subscription SET custom_feed_url = 'https://x.example.invalid/rss'").await;
        b.sync(&base).await.unwrap();
        settle().await;
        assert_eq!(b.sub(1).await.unwrap().status, "paused", "别处只填了自定义 RSS，不能当作我们的存下过");

        lose("DELETE FROM subscription").await;
        a.sql("INSERT INTO subscription (anime_id, keyword) VALUES (1, '番')").await;
        settle().await;
        assert!(a.sub(1).await.is_some() && b.sub(1).await.is_some());

        lose("INSERT INTO anime (id, name, name_cn) VALUES (2, 'n', '二'); INSERT INTO subscription (anime_id, keyword) VALUES (2, '二')").await;
        a.sql("DELETE FROM subscription WHERE anime_id = 2").await;
        settle().await;
        assert!(a.sub(2).await.is_none() && b.sub(2).await.is_none());

        a.play(1, 1, 0.0, true).await;
        lose("SELECT 1").await;
        progress::set_watched(&a.host.db, 1, &[EpisodeKey::main(1)], false, progress::host_seq())
            .await
            .unwrap();
        settle().await;
        assert!(!a.progress(1, "ep:1").await.unwrap().finished && !b.progress(1, "ep:1").await.unwrap().finished);

        // 没改回去的照常算提交成功，不再重复提交
        lose("UPDATE subscription SET status = 'paused'").await;
        let pushes = server.lock().unwrap().pushes;
        settle().await;
        assert_eq!(server.lock().unwrap().pushes, pushes);
        assert_eq!(b.sub(1).await.unwrap().status, "paused");
    }

    /// 两台设备随机修改、随机丢失回应，最后总能一致，并且不再有要同步的内容
    #[tokio::test]
    async fn random_edits_always_converge() {
        let (server, base, a, b) = setup().await;
        let mut seed = 7u64;
        let mut next = move |n: u64| {
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            (seed >> 33) % n
        };
        a.add(1).await;
        b.add(1).await;
        for round in 0..60 {
            for _ in 0..next(4) {
                let d = if next(2) == 0 { &a } else { &b };
                match next(7) {
                    0 => d.sql("UPDATE subscription SET status = 'paused'").await,
                    1 => d.sql("UPDATE subscription SET status = 'active'").await,
                    2 => d.sql("UPDATE subscription SET start_episode = 3, range_confirmed = 1").await,
                    3 => d.sql("UPDATE subscription SET start_episode = NULL, resolution = '720p'").await,
                    4 => d.sql("DELETE FROM subscription").await,
                    5 if d.sub(1).await.is_none() => d.sql("INSERT INTO subscription (anime_id, keyword) VALUES (1, '番')").await,
                    _ => d.play(1, 1 + next(2) as i64, (next(9) * 10) as f64, next(5) == 0).await,
                }
                if next(3) == 0 {
                    server.lock().unwrap().lose_reply = next(4) == 0;
                    let _ = d.sync(&base).await;
                }
            }
            server.lock().unwrap().lose_reply = false;
            for d in [&a, &b, &a, &b] {
                d.sync(&base).await.unwrap();
            }
            for d in [&a, &b] {
                assert!(!has_local_changes(&d.host.db).await.unwrap(), "第 {round} 轮没有同步完");
            }
            let view = |s: Option<Subscription>| s.map(|s| (s.status, s.start_episode, s.resolution, s.range_confirmed));
            assert_eq!(view(a.sub(1).await), view(b.sub(1).await), "第 {round} 轮追番不一致");
            for key in ["ep:1", "ep:2"] {
                let view = |p: Option<progress::Progress>| p.map(|p| (p.position, p.finished));
                assert_eq!(view(a.progress(1, key).await), view(b.progress(1, key).await), "第 {round} 轮 {key} 不一致");
            }
        }
    }

    #[tokio::test]
    async fn clock_skew_never_reverts_later_progress() {
        let (server, base, a, b) = setup().await;
        // A 的时钟快一小时：看到 100 秒
        a.play(1, 1, 100.0, false).await;
        a.sql("UPDATE episode_progress SET updated_at = strftime('%Y-%m-%d %H:%M:%f', 'now', '+1 hour')")
            .await;
        a.sync(&base).await.unwrap();
        b.sync(&base).await.unwrap();
        // B 接着看到 500 秒，两边都要变成 500
        b.play(1, 1, 500.0, false).await;
        b.sync(&base).await.unwrap();
        assert_eq!(server.lock().unwrap().progress(1, "ep:1")["position"], 500.0);
        a.sync(&base).await.unwrap();
        b.sync(&base).await.unwrap();
        for d in [&a, &b] {
            assert_eq!(d.progress(1, "ep:1").await.unwrap().position, 500.0);
            assert!(!has_local_changes(&d.host.db).await.unwrap());
        }
        assert_eq!(server.lock().unwrap().progress(1, "ep:1")["position"], 500.0);
    }

    #[tokio::test]
    async fn wider_range_from_elsewhere_waits_and_unwatched_choice_is_kept() {
        let (_server, base, a, b) = setup().await;
        a.add(2).await;
        for ep in 1..=10 {
            a.play(2, ep, 0.0, true).await;
        }
        a.sync(&base).await.unwrap();
        b.sync(&base).await.unwrap();
        let id = b.sub(2).await.unwrap().id;
        subs::start_held_downloads(&b.host, vec![id], true).await.unwrap();
        // 之后再改跳过的集，不会把略过的已看集又下回来
        let patch = serde_json::from_value(json!({ "startEpisode": 5, "skippedEpisodes": "12" })).unwrap();
        subs::update_subscription(&b.host, id, patch).await.unwrap();
        let s = b.sub(2).await.unwrap();
        assert_eq!((s.local_skipped.as_str(), s.download_hold), ("1-10", false));
        b.sync(&base).await.unwrap();
        a.sync(&base).await.unwrap();
        // 收窄范围不打扰；放宽到本机没打算下的集才要确认
        a.sql("UPDATE subscription SET start_episode = 6").await;
        a.sync(&base).await.unwrap();
        b.sync(&base).await.unwrap();
        assert!(!b.sub(2).await.unwrap().download_hold);
        a.sql("UPDATE subscription SET start_episode = NULL").await;
        a.sync(&base).await.unwrap();
        b.sync(&base).await.unwrap();
        assert!(!b.sub(2).await.unwrap().download_hold, "多出来的都是略过的已看集");
        a.sql("UPDATE subscription SET skipped_episodes = ''").await;
        a.sync(&base).await.unwrap();
        b.sync(&base).await.unwrap();
        assert!(b.sub(2).await.unwrap().download_hold);
        // 又要确认时：「全部下载」把略过的集也算进去，「只下没看过的」不算
        let plan = subs::get_held_downloads(&b.host).await.unwrap();
        assert_eq!((plan.items[0].episodes, plan.items[0].unwatched), (Some(12), Some(2)));
        // 没看过的导入齐了就自动放开，略过的集仍然略过
        b.sql(
            "INSERT INTO media_file (anime_id, title, episode, path, size, source) VALUES (2, 't', 11, '/11', 1, 'import'), (2, 't', 12, '/12', 1, 'import')",
        )
        .await;
        assert!(crate::subscription::held::release_complete(&b.host, &[2]).await.unwrap());
        let s = b.sub(2).await.unwrap();
        assert_eq!((s.local_skipped.as_str(), s.download_hold), ("1-10", false));
    }

    #[tokio::test]
    async fn rejected_items_do_not_block_others_or_loop() {
        let (server, base, a, _) = setup().await;
        a.add(7701).await;
        a.sql("UPDATE subscription SET keyword = 'too long'").await;
        // 旧版本留下的不规范的键：不同步，也不算有改动
        a.sql("INSERT INTO episode_progress (anime_id, episode_key, position, updated_at) VALUES (7701, 'ep:01', 9, '2026-01-01T00:00:00Z')")
            .await;
        a.sync(&base).await.unwrap();
        assert!(server.lock().unwrap().items.is_empty());
        assert!(!has_local_changes(&a.host.db).await.unwrap(), "被拒的内容不反复提交");

        // 别的改动照常提交
        a.play(7701, 1, 50.0, false).await;
        assert!(has_local_changes(&a.host.db).await.unwrap());
        a.sync(&base).await.unwrap();
        assert_eq!(server.lock().unwrap().progress(7701, "ep:1")["position"], 50.0);

        // 改成合规的内容后能交上去
        a.sql("UPDATE subscription SET keyword = 'ok'").await;
        a.sync(&base).await.unwrap();
        assert_eq!(server.lock().unwrap().follow(7701)["keyword"], "ok");
        a.sql("UPDATE subscription SET keyword = 'ok2'").await;
        assert!(has_local_changes(&a.host.db).await.unwrap());
    }

    #[test]
    fn retries_back_off() {
        assert_eq!(backoff(1), BACKOFF_FIRST);
        assert_eq!(backoff(3), BACKOFF_FIRST * 4);
        assert_eq!(backoff(u32::MAX), BACKOFF_MAX);
    }
}
