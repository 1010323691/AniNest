//! 共享 HTTP 客户端：统一 User-Agent、超时、代理、重试与本地缓存。

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex as StdMutex, RwLock};
use std::time::Duration;

use reqwest::{Client, StatusCode};
use sqlx::SqlitePool;

use crate::config::{MirrorHosts, NetworkSettings};
use crate::core::{AppError, AppResult};

pub const USER_AGENT: &str = concat!("AniNest/", env!("CARGO_PKG_VERSION"), " (https://github.com/aninest/aninest)");
const MAX_BODY_BYTES: usize = 8 * 1024 * 1024;
const CACHE_KEEP_SECS: i64 = 30 * 24 * 3600;

/// 一次请求失败的类别
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FailKind {
    /// 连不上或超时
    Unreachable,
    /// 服务端暂时出错（429、5xx）
    Server,
    /// 请求本身有问题（404 等 4xx），或读取响应时出错：不重试、不换源
    Request,
}

/// 失败在哪一环：给界面说明原因用（[`FailKind`] 只决定要不要重试、换源）
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub enum IssueKind {
    /// 没连上：域名解析失败、拒绝连接、连接或握手超时
    NoConnection,
    /// 连上了，但没有等到完整的响应
    NoResponse,
    /// 连上了，服务器报错（429、5xx）
    Server,
    /// 连上了，请求被拒绝（404 以外的 4xx）
    Rejected,
    /// 连上了，没有这项内容（404）
    NotFound,
    /// 连上了，返回的内容不是有效数据
    BadContent,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
pub struct Issue {
    pub kind: IssueKind,
    /// HTTP 状态码；没有收到响应时为空
    pub status: Option<u16>,
}

impl From<IssueKind> for Issue {
    fn from(kind: IssueKind) -> Self {
        Self { kind, status: None }
    }
}

#[derive(Debug)]
pub struct Failure {
    pub kind: FailKind,
    pub issue: Issue,
    pub error: AppError,
}

pub struct Http {
    #[cfg(test)]
    pub(crate) byte_requests: AtomicU64,
    client: RwLock<Client>,
    /// 下载外部来源提供的种子用：跟随重定向时拒绝跳到本机或局域网地址
    public_client: RwLock<Client>,
    /// 带凭据的请求（AniNest 云服务）用：不跟随重定向，免得令牌与请求体被转给别的主机或降级到 HTTP
    no_redirect_client: RwLock<Client>,
    bangumi_mirror: RwLock<Option<MirrorHosts>>,
    db: SqlitePool,
    /// 正在请求中的缓存键：同一个键同时只发一次
    inflight: StdMutex<HashMap<String, Arc<Flight>>>,
    /// 网络设置版本：每次改代理或备用源加一，旧设置下发出的请求结果据此作废
    generation: AtomicU64,
}

pub struct HttpConfiguration {
    client: Client,
    public: Client,
    no_redirect: Client,
    mirror: Option<MirrorHosts>,
}

/// 一个缓存键上的请求排队：同一时刻只有一个请求在发
#[derive(Default)]
struct Flight {
    /// 已结束的请求次数：排队者据此知道等待期间有没有人请求过
    finished: AtomicU64,
    /// 最近一次请求的失败（成功时清空）；持有这把锁才能发请求
    failed: tokio::sync::Mutex<Option<AppError>>,
}

impl Http {
    pub fn new(network: &NetworkSettings, db: SqlitePool) -> AppResult<Self> {
        Ok(Self {
            #[cfg(test)]
            byte_requests: AtomicU64::new(0),
            client: RwLock::new(build_client(network, ClientKind::General)?),
            public_client: RwLock::new(build_client(network, ClientKind::PublicOnly)?),
            no_redirect_client: RwLock::new(build_client(network, ClientKind::NoRedirect)?),
            bangumi_mirror: RwLock::new(network.mirror_hosts()),
            db,
            inflight: StdMutex::new(HashMap::new()),
            generation: AtomicU64::new(0),
        })
    }

    pub fn prepare(network: &NetworkSettings) -> AppResult<HttpConfiguration> {
        Ok(HttpConfiguration {
            client: build_client(network, ClientKind::General)?,
            public: build_client(network, ClientKind::PublicOnly)?,
            no_redirect: build_client(network, ClientKind::NoRedirect)?,
            mirror: network.mirror_hosts(),
        })
    }

    /// 应用已校验的网络配置，并释放等待旧配置请求的调用。
    pub fn install(&self, config: HttpConfiguration) {
        *self.client.write().unwrap_or_else(|e| e.into_inner()) = config.client;
        *self.public_client.write().unwrap_or_else(|e| e.into_inner()) = config.public;
        *self.no_redirect_client.write().unwrap_or_else(|e| e.into_inner()) = config.no_redirect;
        *self.bangumi_mirror.write().unwrap_or_else(|e| e.into_inner()) = config.mirror;
        self.generation.fetch_add(1, Ordering::SeqCst);
        self.inflight.lock().unwrap_or_else(|e| e.into_inner()).clear();
    }

    /// 当前网络设置版本（见 [`Self::install`]）
    pub fn generation(&self) -> u64 {
        self.generation.load(Ordering::SeqCst)
    }

    /// 当前启用的 Bangumi 备用数据源
    pub fn bangumi_mirror(&self) -> Option<MirrorHosts> {
        self.bangumi_mirror.read().ok().and_then(|m| m.clone())
    }

    fn client(&self) -> Client {
        self.client.read().map(|c| c.clone()).unwrap_or_default()
    }

    /// 下载大文件（插帧运行环境）用：走当前代理设置；客户端默认 30 秒整体超时，调用方要按请求放宽
    pub fn download_client(&self) -> Client {
        self.client()
    }

    /// GET 文本，失败时按指数退避重试（网络错误、429、5xx）。
    pub async fn get_text(&self, url: &str) -> AppResult<String> {
        self.request_text(|c| c.get(url)).await
    }

    /// 带 Bearer 令牌与 Accept 头的 GET（查询镜像仓库用），重试策略同 [`Self::get_text`]
    #[cfg(feature = "server")]
    pub async fn get_text_bearer(&self, url: &str, token: &str, accept: &str) -> AppResult<String> {
        self.request_text(|c| c.get(url).bearer_auth(token).header(reqwest::header::ACCEPT, accept))
            .await
    }

    /// 只试一次的 GET，失败时说明是哪一类失败，供调用方决定要不要换源
    pub async fn try_get_text(&self, url: &str) -> Result<String, Failure> {
        self.try_once(|c| c.get(url)).await
    }

    pub async fn try_post_json_text(&self, url: &str, body: &serde_json::Value) -> Result<String, Failure> {
        self.try_once(|c| c.post(url).json(body)).await
    }

    /// GET 二进制内容（如 .torrent），带大小限制与重试。
    /// `allow_private` 为假时（地址来自外部 RSS），拒绝访问本机与局域网地址，重定向也一样。
    pub async fn get_bytes(&self, url: &str, allow_private: bool) -> AppResult<Vec<u8>> {
        #[cfg(test)]
        self.byte_requests.fetch_add(1, Ordering::Relaxed);
        let client = if allow_private {
            self.client()
        } else {
            ensure_public(url).await?;
            self.public_client.read().map(|c| c.clone()).unwrap_or_default()
        };
        let mut last_err = None;
        for attempt in 0..3u32 {
            if attempt > 0 {
                tokio::time::sleep(Duration::from_millis(500 * 3u64.pow(attempt - 1))).await;
            }
            match client.get(url).send().await {
                Ok(resp) if resp.status().is_success() => return read_limited(resp, MAX_BODY_BYTES * 3).await,
                Ok(resp) if resp.status().is_server_error() || resp.status() == StatusCode::TOO_MANY_REQUESTS => {
                    last_err = Some(AppError::Network(format!("服务器暂时不可用（{}）", resp.status())));
                }
                // 其他 4xx 是地址本身的问题，重试无用：归为校验错误，供派发区分确定性失败
                Ok(resp) => return Err(AppError::validation("url", format!("请求失败（{}）", resp.status()))),
                Err(e) => last_err = Some(network_error(e)),
            }
        }
        Err(last_err.unwrap_or_else(|| AppError::Network("请求失败".into())))
    }

    /// 探测只发一个请求，限制响应体，失败视为没有热度数据。
    pub(crate) async fn tracker_scrape(&self, url: &str) -> Option<Vec<u8>> {
        ensure_public(url).await.ok()?;
        let client = self.public_client.read().ok()?.clone();
        let response = client.get(url).send().await.ok()?;
        if !response.status().is_success() {
            return None;
        }
        read_limited(response, 16 * 1024).await.ok()
    }

    /// 只发一次、不重试，返回状态码与响应正文（推送通知用：服务的错误说明在正文里）。
    /// 错误信息不含请求地址：地址里可能带令牌
    pub async fn send_once(&self, build: impl FnOnce(&Client) -> reqwest::RequestBuilder) -> AppResult<(u16, String)> {
        Self::send_once_with(&self.client(), build).await
    }

    /// 同 [`Self::send_once`]，但不跟随重定向（3xx 原样返回给调用方）：请求带令牌或口令时用，
    /// 免得 307/308 把请求头与请求体转给别的主机或降级到 HTTP
    pub async fn send_once_no_redirect(&self, build: impl FnOnce(&Client) -> reqwest::RequestBuilder) -> AppResult<(u16, String)> {
        let client = self.no_redirect_client.read().map(|c| c.clone()).unwrap_or_default();
        Self::send_once_with(&client, build).await
    }

    async fn send_once_with(client: &Client, build: impl FnOnce(&Client) -> reqwest::RequestBuilder) -> AppResult<(u16, String)> {
        let resp = build(client).send().await.map_err(|e| network_error(e.without_url()))?;
        let status = resp.status().as_u16();
        // 响应正文只用来给出错误说明，读取失败不影响结果
        let bytes = read_limited(resp, MAX_BODY_BYTES).await.unwrap_or_default();
        Ok((status, String::from_utf8_lossy(&bytes).into_owned()))
    }

    /// 带自定义请求头的 GET，重试策略同 [`Self::get_text`]。请求头每次尝试重新生成（签名带时间戳），
    /// 响应正文上限为 `max_bytes`
    pub async fn get_text_with(&self, url: &str, headers: impl Fn() -> Vec<(&'static str, String)>, max_bytes: usize) -> AppResult<String> {
        self.request_text_limited(
            |c| headers().into_iter().fold(c.get(url), |req, (name, value)| req.header(name, value)),
            max_bytes,
        )
        .await
    }

    /// 失败时按指数退避重试（网络错误、429、5xx），最多 3 次
    async fn request_text(&self, build: impl Fn(&Client) -> reqwest::RequestBuilder) -> AppResult<String> {
        self.request_text_limited(build, MAX_BODY_BYTES).await
    }

    async fn request_text_limited(&self, build: impl Fn(&Client) -> reqwest::RequestBuilder, max_bytes: usize) -> AppResult<String> {
        let mut delay = Duration::from_millis(500);
        let mut last_err = None;
        for attempt in 0..3 {
            if attempt > 0 {
                tokio::time::sleep(delay).await;
                delay *= 3;
            }
            match self.try_once_limited(&build, max_bytes).await {
                Ok(text) => return Ok(text),
                Err(f) if f.kind == FailKind::Request => return Err(f.error),
                Err(f) => last_err = Some(f.error),
            }
        }
        Err(last_err.unwrap_or_else(|| AppError::Network("请求失败".into())))
    }

    async fn try_once(&self, build: impl Fn(&Client) -> reqwest::RequestBuilder) -> Result<String, Failure> {
        self.try_once_limited(build, MAX_BODY_BYTES).await
    }

    async fn try_once_limited(&self, build: impl Fn(&Client) -> reqwest::RequestBuilder, max_bytes: usize) -> Result<String, Failure> {
        let resp = build(&self.client()).send().await.map_err(|e| Failure {
            kind: FailKind::Unreachable,
            // 连接阶段的超时也算没连上；连上之后的超时、断开才是「没有响应」
            issue: if e.is_connect() { IssueKind::NoConnection } else { IssueKind::NoResponse }.into(),
            error: network_error(e),
        })?;
        let status = resp.status();
        let fail = |kind, issue, error| Failure {
            kind,
            issue: Issue {
                kind: issue,
                status: Some(status.as_u16()),
            },
            error,
        };
        if status.is_success() {
            // 读取中断或内容过大：与原先一样不重试
            let bytes = read_limited(resp, max_bytes)
                .await
                .map_err(|e| fail(FailKind::Request, IssueKind::NoResponse, e))?;
            return Ok(String::from_utf8_lossy(&bytes).into_owned());
        }
        if status == StatusCode::TOO_MANY_REQUESTS || status.is_server_error() {
            return Err(fail(
                FailKind::Server,
                IssueKind::Server,
                AppError::Network(format!("服务器暂时不可用（{status}）")),
            ));
        }
        if status == StatusCode::NOT_FOUND {
            return Err(fail(FailKind::Request, IssueKind::NotFound, AppError::NotFound));
        }
        Err(fail(FailKind::Request, IssueKind::Rejected, AppError::Network(format!("请求失败（{status}）"))))
    }

    /// 清理 30 天未更新的缓存条目（离线回退只需近期副本），启动时执行一次。
    /// 放送日历与季度番剧列表不清理：页面总是先显示缓存，保证任何时候都有内容可看。
    /// 追过、入过库的番（`anime` 表里有）的条目与章节也不清理：Bangumi 连不上时详情页和播放目录靠它们显示
    pub async fn prune_cache(&self) {
        let cutoff = chrono::Utc::now().timestamp() - CACHE_KEEP_SECS;
        let sql = "DELETE FROM http_cache WHERE fetched_at < ? AND key NOT LIKE '%api.bgm.tv/calendar' AND key NOT LIKE '%api.bgm.tv/v0/subjects?type=2&cat=_&year=%' AND key NOT LIKE 'bangumi-data:%' \
            AND NOT EXISTS (SELECT 1 FROM anime a WHERE http_cache.key = 'https://api.bgm.tv/v0/subjects/' || a.id \
                OR http_cache.key LIKE 'https://api.bgm.tv/v0/episodes?subject_id=' || a.id || '&%')";
        if let Err(e) = sqlx::query(sql).bind(cutoff).execute(&self.db).await {
            tracing::warn!(error = %e, "清理网络缓存失败");
        }
        // 旧版季度列表按排名排序，会漏掉还没有排名的番，已不再使用
        if let Err(e) = sqlx::query("DELETE FROM http_cache WHERE key LIKE '%api.bgm.tv/v0/subjects?type=2&cat=%&sort=rank&%'")
            .execute(&self.db)
            .await
        {
            tracing::warn!(error = %e, "清理旧版番剧列表缓存失败");
        }
        // 旧版把接口以 200 返回的报错网页也缓存了下来，之后一直读到它、解析失败
        let sql = "DELETE FROM http_cache WHERE key LIKE 'https://api.bgm.tv/%' AND substr(ltrim(body, ' ' || char(9, 10, 13)), 1, 1) NOT IN ('{', '[')";
        if let Err(e) = sqlx::query(sql).execute(&self.db).await {
            tracing::warn!(error = %e, "清理无效的 Bangumi 缓存失败");
        }
    }

    /// 缓存内容不是 JSON（旧版缓存下来的报错网页）就删掉，下次按没有缓存重新请求
    pub async fn forget_invalid_json(&self, key: &str) {
        let Ok(Some((body, _))) = self.read_cache(key).await else { return };
        if serde_json::from_str::<serde::de::IgnoredAny>(&body).is_ok() {
            return;
        }
        tracing::warn!(key, "缓存内容无效，已丢弃");
        if let Err(e) = sqlx::query("DELETE FROM http_cache WHERE key = ?").bind(key).execute(&self.db).await {
            tracing::warn!(key, error = %e, "删除无效缓存失败");
        }
    }

    /// 带缓存的 GET：TTL 内直接返回本地副本；网络失败时回退到过期缓存。
    pub async fn get_cached(&self, url: &str, ttl: Duration) -> AppResult<String> {
        self.cached(url, ttl, || self.get_text(url)).await
    }

    pub async fn cached<F, Fut>(&self, key: &str, ttl: Duration, fetch: F) -> AppResult<String>
    where
        F: FnOnce() -> Fut,
        Fut: Future<Output = AppResult<String>>,
    {
        Ok(self.cached_entry(key, ttl, false, fetch).await?.0)
    }

    /// 同 [`Self::cached`]，另返回内容的抓取时间（Unix 秒）。
    /// `prefer_cache` 为真时只要有缓存（不论新旧）就直接返回，没有缓存才请求。
    /// 同一个键同时只发一次请求：后到的等先到的取完，直接用它的结果——成功就用刚写入的缓存，
    /// 失败就沿用同样的失败（有旧缓存给旧缓存），不再自己重试一遍（例如后台预加载与打开页面撞上同一季）
    pub async fn cached_entry<F, Fut>(&self, key: &str, ttl: Duration, prefer_cache: bool, fetch: F) -> AppResult<(String, i64)>
    where
        F: FnOnce() -> Fut,
        Fut: Future<Output = AppResult<String>>,
    {
        let usable = |row: &Option<(String, i64)>| {
            let now = chrono::Utc::now().timestamp();
            row.as_ref().filter(|(_, at)| prefer_cache || now - at < ttl.as_secs() as i64).cloned()
        };
        if let Some(hit) = usable(&self.read_cache(key).await?) {
            return Ok(hit);
        }
        let flight = self.join_flight(key);
        let joined = flight.finished.load(Ordering::SeqCst);
        let mut failed = flight.failed.lock().await;
        let result = async {
            let row = self.read_cache(key).await?;
            if let Some(hit) = usable(&row) {
                return Ok(hit);
            }
            // 等待期间别人刚请求失败：直接沿用
            if flight.finished.load(Ordering::SeqCst) != joined
                && let Some(e) = failed.as_ref()
            {
                return row.ok_or_else(|| e.replicate());
            }
            let outcome = fetch().await;
            *failed = outcome.as_ref().err().map(AppError::replicate);
            flight.finished.fetch_add(1, Ordering::SeqCst);
            self.store(key, row, outcome).await
        }
        .await;
        drop(failed);
        self.leave_flight(key, flight);
        result
    }

    /// 只读本地缓存（不论新旧），不发请求、也不参与同键请求排队
    pub async fn cached_row(&self, key: &str) -> Option<(String, i64)> {
        self.read_cache(key).await.ok().flatten()
    }

    async fn read_cache(&self, key: &str) -> AppResult<Option<(String, i64)>> {
        Ok(sqlx::query_as("SELECT body, fetched_at FROM http_cache WHERE key = ?")
            .bind(key)
            .fetch_optional(&self.db)
            .await?)
    }

    fn join_flight(&self, key: &str) -> Arc<Flight> {
        let mut map = self.inflight.lock().unwrap_or_else(|e| e.into_inner());
        map.entry(key.to_owned()).or_default().clone()
    }

    /// 最后一个离开的清掉这个键的记录（表里一份、自己一份）；
    /// 表里已换成改设置后新建的记录时不动它
    fn leave_flight(&self, key: &str, flight: Arc<Flight>) {
        let mut map = self.inflight.lock().unwrap_or_else(|e| e.into_inner());
        if map.get(key).is_some_and(|f| Arc::ptr_eq(f, &flight)) && Arc::strong_count(&flight) <= 2 {
            map.remove(key);
        }
    }

    /// 请求成功写入缓存；失败时有旧缓存就退回旧缓存
    async fn store(&self, key: &str, row: Option<(String, i64)>, outcome: AppResult<String>) -> AppResult<(String, i64)> {
        let now = chrono::Utc::now().timestamp();
        match outcome {
            Ok(body) => {
                sqlx::query("INSERT INTO http_cache (key, body, fetched_at) VALUES (?, ?, ?) ON CONFLICT(key) DO UPDATE SET body = excluded.body, fetched_at = excluded.fetched_at")
                    .bind(key)
                    .bind(&body)
                    .bind(now)
                    .execute(&self.db)
                    .await?;
                Ok((body, now))
            }
            Err(e) => match row {
                Some((body, at)) => {
                    tracing::warn!(key, error = %e, "请求失败，使用过期缓存");
                    Ok((body, at))
                }
                None => Err(e),
            },
        }
    }
}

/// 边读边计数（gzip 解压后的字节），超过上限立即中止，不把超大响应整个读进内存
async fn read_limited(mut resp: reqwest::Response, limit: usize) -> AppResult<Vec<u8>> {
    let too_large = || AppError::Network("响应内容过大".into());
    if resp.content_length().is_some_and(|n| n > limit as u64) {
        return Err(too_large());
    }
    let mut out = Vec::new();
    while let Some(chunk) = resp.chunk().await.map_err(network_error)? {
        if out.len() + chunk.len() > limit {
            return Err(too_large());
        }
        out.extend_from_slice(&chunk);
    }
    Ok(out)
}

/// 本机、局域网、链路本地等不应由外部来源驱动访问的地址
pub fn is_private_ip(ip: std::net::IpAddr) -> bool {
    use std::net::IpAddr;
    match ip {
        IpAddr::V4(v4) => {
            v4.is_loopback() || v4.is_private() || v4.is_link_local() || v4.is_unspecified() || v4.is_broadcast()
                // 100.64.0.0/10 运营商级 NAT
                || (v4.octets()[0] == 100 && (v4.octets()[1] & 0xc0) == 64)
        }
        IpAddr::V6(v6) => match v6.to_ipv4_mapped() {
            Some(v4) => is_private_ip(IpAddr::V4(v4)),
            None => v6.is_loopback() || v6.is_unspecified() || (v6.segments()[0] & 0xfe00) == 0xfc00 || (v6.segments()[0] & 0xffc0) == 0xfe80,
        },
    }
}

fn host_is_private_literal(host: &str) -> bool {
    let h = host.trim_start_matches('[').trim_end_matches(']');
    h.eq_ignore_ascii_case("localhost") || h.to_ascii_lowercase().ends_with(".localhost") || h.parse().is_ok_and(is_private_ip)
}

/// 请求前解析目标主机，指向本机或局域网时拒绝（解析失败时交给请求本身报错，例如只能经代理解析的域名）
async fn ensure_public(url: &str) -> AppResult<()> {
    let blocked = || AppError::Network("下载地址指向本机或局域网，已拒绝".into());
    let parsed = url::Url::parse(url).map_err(|_| AppError::Network("下载地址无效".into()))?;
    let host = parsed.host_str().ok_or_else(|| AppError::Network("下载地址无效".into()))?;
    if host_is_private_literal(host) {
        return Err(blocked());
    }
    let port = parsed.port_or_known_default().unwrap_or(80);
    if let Ok(addrs) = tokio::net::lookup_host((host, port)).await
        && addrs.into_iter().any(|a| is_private_ip(a.ip()))
    {
        return Err(blocked());
    }
    Ok(())
}

/// 只返回公网地址的 DNS 解析器（外部来源的下载专用）
struct PublicResolver;

impl reqwest::dns::Resolve for PublicResolver {
    fn resolve(&self, name: reqwest::dns::Name) -> reqwest::dns::Resolving {
        let host = name.as_str().to_owned();
        Box::pin(async move {
            let addrs: Vec<std::net::SocketAddr> = tokio::net::lookup_host((host.as_str(), 0)).await?.filter(|a| !is_private_ip(a.ip())).collect();
            if addrs.is_empty() {
                return Err(format!("{host} 解析到本机或局域网地址，已拒绝").into());
            }
            Ok(Box::new(addrs.into_iter()) as reqwest::dns::Addrs)
        })
    }
}

fn network_error(e: reqwest::Error) -> AppError {
    if e.is_timeout() {
        AppError::Network("连接超时，请检查网络或代理设置".into())
    } else if e.is_connect() {
        AppError::Network("无法连接服务器，请检查网络或代理设置".into())
    } else {
        AppError::Network(format!("网络错误：{e}"))
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ClientKind {
    General,
    /// 下载外部来源提供的种子：拒绝本机与局域网地址
    PublicOnly,
    /// 带凭据的请求：不跟随重定向
    NoRedirect,
}

fn build_client(network: &NetworkSettings, kind: ClientKind) -> AppResult<Client> {
    let mut builder = Client::builder()
        .user_agent(USER_AGENT)
        .connect_timeout(Duration::from_secs(10))
        .timeout(Duration::from_secs(30))
        .gzip(true);
    // Android System Trust Manager can reject valid chains with no OCSP URL.
    // Use Mozilla roots with rustls chain and hostname verification.
    #[cfg(target_os = "android")]
    {
        let roots = rustls::RootCertStore::from_iter(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
        let mut tls = rustls::ClientConfig::builder_with_provider(rustls::crypto::aws_lc_rs::default_provider().into())
            .with_safe_default_protocol_versions()
            .map_err(|e| AppError::Network(e.to_string()))?
            .with_root_certificates(roots)
            .with_no_client_auth();
        tls.alpn_protocols = vec![b"h2".to_vec(), b"http/1.1".to_vec()];
        builder = builder.tls_backend_preconfigured(tls);
    }
    if kind == ClientKind::NoRedirect {
        builder = builder.redirect(reqwest::redirect::Policy::none());
    }
    if kind == ClientKind::PublicOnly {
        // 域名解析结果在实际连接时过滤：重定向到解析为内网的域名、或两次解析结果不同（DNS 重绑定）都会被拒绝
        builder = builder.dns_resolver(PublicResolver);
        builder = builder.redirect(reqwest::redirect::Policy::custom(|attempt| {
            // 公开 tracker 白名单只允许原始地址，不跟随重定向转交 info_hash。
            if attempt
                .previous()
                .first()
                .is_some_and(|url| url.path() == "/scrape" && url.query().is_some_and(|q| q.starts_with("info_hash=")))
            {
                attempt.stop()
            } else if attempt.previous().len() >= 10 {
                attempt.error("重定向次数过多")
            } else if attempt.url().host_str().is_some_and(host_is_private_literal) {
                attempt.error("重定向到本机或局域网地址，已拒绝")
            } else {
                attempt.follow()
            }
        }));
    }
    if !network.proxy_url.is_empty() {
        let proxy = reqwest::Proxy::all(&network.proxy_url).map_err(|e| AppError::validation("network.proxyUrl", format!("代理地址无效：{e}")))?;
        builder = builder.proxy(proxy);
    }
    builder.build().map_err(|e| AppError::Platform(format!("初始化网络失败：{e}")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn cache_first_returns_stale_copy_and_refresh_respects_ttl() {
        let tmp = tempfile::tempdir().unwrap();
        let db = crate::database::connect(&tmp.path().join("t.db")).await.unwrap();
        let http = Http::new(&Default::default(), db.clone()).unwrap();
        let old = chrono::Utc::now().timestamp() - 7 * 3600;
        sqlx::query("INSERT INTO http_cache (key, body, fetched_at) VALUES ('k', 'old', ?)")
            .bind(old)
            .execute(&db)
            .await
            .unwrap();
        let ttl = Duration::from_secs(6 * 3600);
        let calls = std::sync::atomic::AtomicUsize::new(0);
        let fetch = || async {
            calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            Ok::<_, AppError>("new".to_owned())
        };

        // 缓存优先：过期也直接返回旧内容，不请求
        assert_eq!(http.cached_entry("k", ttl, true, fetch).await.unwrap(), ("old".to_owned(), old));
        assert_eq!(calls.load(std::sync::atomic::Ordering::SeqCst), 0);
        // 刷新：超过更新周期才请求
        let (body, at) = http.cached_entry("k", ttl, false, fetch).await.unwrap();
        assert_eq!(body, "new");
        assert!(at > old);
        assert_eq!(calls.load(std::sync::atomic::Ordering::SeqCst), 1);
        // 刚更新过：再刷新也不请求
        assert_eq!(http.cached_entry("k", ttl, false, fetch).await.unwrap().0, "new");
        assert_eq!(calls.load(std::sync::atomic::Ordering::SeqCst), 1);
        // 刷新失败时回退到旧缓存，抓取时间不变
        let failing = || async { Err::<String, _>(AppError::Network("断网".into())) };
        assert_eq!(http.cached_entry("k", Duration::ZERO, false, failing).await.unwrap(), ("new".to_owned(), at));
    }

    #[tokio::test]
    async fn prune_keeps_details_of_known_anime() {
        let tmp = tempfile::tempdir().unwrap();
        let db = crate::database::connect(&tmp.path().join("t.db")).await.unwrap();
        let http = Http::new(&Default::default(), db.clone()).unwrap();
        sqlx::query("INSERT INTO anime (id, name) VALUES (12, 'A')").execute(&db).await.unwrap();
        let keep = [
            "https://api.bgm.tv/v0/subjects/12",
            "https://api.bgm.tv/v0/episodes?subject_id=12&type=0&limit=200&offset=0",
            "https://api.bgm.tv/v0/episodes?subject_id=12&type=1&limit=200&offset=200",
        ];
        let drop = [
            "https://api.bgm.tv/v0/subjects/1",
            "https://api.bgm.tv/v0/subjects/123",
            "https://api.bgm.tv/v0/subjects/12/subjects",
            "https://api.bgm.tv/v0/episodes?subject_id=123&type=0&limit=200&offset=0",
            "https://example.invalid/rss",
        ];
        for key in keep.iter().chain(&drop) {
            sqlx::query("INSERT INTO http_cache (key, body, fetched_at) VALUES (?, '{}', 0)")
                .bind(key)
                .execute(&db)
                .await
                .unwrap();
        }
        http.prune_cache().await;
        let mut left: Vec<String> = sqlx::query_scalar("SELECT key FROM http_cache").fetch_all(&db).await.unwrap();
        left.sort();
        let mut want = keep.map(str::to_owned).to_vec();
        want.sort();
        assert_eq!(left, want);
    }

    #[test]
    fn private_addresses_are_detected() {
        for h in [
            "127.0.0.1",
            "10.0.0.5",
            "192.168.3.100",
            "172.16.0.1",
            "169.254.1.1",
            "[::1]",
            "[fd00::1]",
            "localhost",
            "100.64.0.1",
            "[::ffff:192.168.1.1]",
        ] {
            assert!(host_is_private_literal(h), "{h}");
        }
        for h in ["8.8.8.8", "a.example.invalid", "[2606:4700::1]"] {
            assert!(!host_is_private_literal(h), "{h}");
        }
    }

    #[tokio::test]
    async fn concurrent_fetches_of_one_key_share_a_single_request() {
        use std::sync::atomic::{AtomicU32, Ordering};
        let tmp = tempfile::tempdir().unwrap();
        let db = crate::database::connect(&tmp.path().join("t.db")).await.unwrap();
        let http = Http::new(&Default::default(), db).unwrap();
        let calls = AtomicU32::new(0);
        let fetch = || async {
            calls.fetch_add(1, Ordering::SeqCst);
            tokio::time::sleep(Duration::from_millis(100)).await;
            Ok("body".to_owned())
        };
        let ttl = Duration::from_secs(60);
        let (a, b, c) = tokio::join!(
            http.cached_entry("k", ttl, false, fetch),
            http.cached_entry("k", ttl, true, fetch),
            http.cached_entry("other", ttl, false, fetch),
        );
        assert_eq!(a.unwrap().0, "body");
        assert_eq!(b.unwrap().0, "body");
        assert_eq!(c.unwrap().0, "body");
        assert_eq!(calls.load(Ordering::SeqCst), 2, "同一个键只请求一次，不同的键各自请求");
        assert!(http.inflight.lock().unwrap().is_empty(), "取完后不留下锁");
    }

    #[tokio::test]
    async fn waiters_share_a_failure_instead_of_retrying() {
        use std::sync::atomic::AtomicU32;
        let tmp = tempfile::tempdir().unwrap();
        let db = crate::database::connect(&tmp.path().join("t.db")).await.unwrap();
        let http = Http::new(&Default::default(), db).unwrap();
        let calls = AtomicU32::new(0);
        let fetch = || async {
            calls.fetch_add(1, Ordering::SeqCst);
            tokio::time::sleep(Duration::from_millis(100)).await;
            Err::<String, _>(AppError::Network("连不上".into()))
        };
        let ttl = Duration::from_secs(60);
        let (a, b) = tokio::join!(http.cached_entry("k", ttl, false, fetch), http.cached_entry("k", ttl, false, fetch));
        assert!(matches!(a, Err(AppError::Network(_))));
        assert!(matches!(b, Err(AppError::Network(_))), "排队者沿用同样的失败");
        assert_eq!(calls.load(Ordering::SeqCst), 1, "失败后排队者不再自己请求一遍");
        // 之后新来的调用照常请求
        assert!(http.cached_entry("k", ttl, false, fetch).await.is_err());
        assert_eq!(calls.load(Ordering::SeqCst), 2);
    }

    #[tokio::test]
    async fn reconfigure_lets_new_requests_skip_a_stuck_one() {
        let tmp = tempfile::tempdir().unwrap();
        let db = crate::database::connect(&tmp.path().join("t.db")).await.unwrap();
        let http = Http::new(&Default::default(), db).unwrap();
        let ttl = Duration::from_secs(60);
        let (started, release) = (tokio::sync::Notify::new(), tokio::sync::Notify::new());
        let stuck = || async {
            started.notify_one();
            release.notified().await;
            Err::<String, _>(AppError::Network("旧代理下超时".into()))
        };
        let fresh = || async { Ok("new".to_owned()) };
        let before = http.generation();
        let (old, new) = tokio::join!(http.cached_entry("k", ttl, false, stuck), async {
            started.notified().await;
            http.install(Http::prepare(&Default::default()).unwrap());
            let new = tokio::time::timeout(Duration::from_secs(1), http.cached_entry("k", ttl, false, fresh)).await;
            // 新请求结束后旧请求才失败，且不能把新请求的排队记录删掉
            let _late = http.join_flight("k");
            release.notify_one();
            new
        });
        assert!(old.is_err());
        assert_eq!(new.expect("改设置后不再等旧请求").unwrap().0, "new");
        assert_eq!(http.generation(), before + 1);
        assert!(http.inflight.lock().unwrap().contains_key("k"), "旧请求离开时不删掉新记录");
    }

    #[tokio::test]
    async fn public_resolver_drops_private_addresses() {
        use reqwest::dns::Resolve;
        let name: reqwest::dns::Name = "localhost".parse().expect("name");
        assert!(PublicResolver.resolve(name).await.is_err(), "localhost 只解析到回环地址");
    }

    #[tokio::test]
    async fn rejects_private_download_targets() {
        assert!(ensure_public("http://127.0.0.1:8080/a.torrent").await.is_err());
        assert!(ensure_public("http://192.168.1.2/a.torrent").await.is_err());
    }
}
