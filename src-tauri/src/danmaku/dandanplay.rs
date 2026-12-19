//! 弹弹play开放弹幕网络（https://www.dandanplay.com）：只读调用公开接口。
//!
//! - 凭据：AppId / AppSecret 在构建时由同名环境变量注入，运行时同名环境变量可覆盖（Docker 自部署用）；
//!   都没有时远端弹幕不可用，本地弹幕照常
//! - 鉴权用签名模式：`base64(sha256(AppId + Timestamp + Path + AppSecret))`，Path 不含域名和查询串
//! - 获取弹幕的接口返回 302 跳到弹幕加速服务，客户端默认跟随

use base64::Engine;
use serde::Deserialize;
use sha2::{Digest, Sha256};

use super::{Comment, Source};
use crate::core::{AppError, AppResult};
use crate::providers::http::Http;

const BASE: &str = "https://api.dandanplay.net";
/// 番剧详情（含剧集列表）
const MAX_DETAIL_BYTES: usize = 8 * 1024 * 1024;
/// 整集弹幕（带第三方关联弹幕时热门番可达数 MB）
const MAX_COMMENT_BYTES: usize = 32 * 1024 * 1024;
const APP_ID: &str = "ANINEST_DANDANPLAY_APP_ID";
const APP_SECRET: &str = "ANINEST_DANDANPLAY_APP_SECRET";
/// 弹弹play没有这个条目时缓存的占位内容，与接口「bangumi 为 null」的返回同形
pub(super) const NOT_FOUND_BODY: &str = r#"{"bangumi":null}"#;

pub struct Credentials {
    id: String,
    secret: String,
}

/// 运行时环境变量优先，其次是构建时注入的值；任一项为空即视为未配置
pub fn credentials() -> Option<Credentials> {
    let pick = |name: &str, built: Option<&'static str>| {
        std::env::var(name)
            .ok()
            .map(|v| v.trim().to_owned())
            .filter(|v| !v.is_empty())
            .or_else(|| built.map(|v| v.trim().to_owned()).filter(|v| !v.is_empty()))
    };
    Some(Credentials {
        id: pick(APP_ID, option_env!("ANINEST_DANDANPLAY_APP_ID"))?,
        secret: pick(APP_SECRET, option_env!("ANINEST_DANDANPLAY_APP_SECRET"))?,
    })
}

pub fn signature(app_id: &str, timestamp: i64, path: &str, secret: &str) -> String {
    let digest = Sha256::digest(format!("{app_id}{timestamp}{path}{secret}").as_bytes());
    base64::engine::general_purpose::STANDARD.encode(digest)
}

pub struct Client<'a> {
    http: &'a Http,
    cred: Credentials,
}

impl<'a> Client<'a> {
    pub fn new(http: &'a Http, cred: Credentials) -> Self {
        Self { http, cred }
    }

    async fn get(&self, path: &str, query: &str, max_bytes: usize) -> AppResult<String> {
        let url = format!("{BASE}{path}{query}");
        let headers = || {
            let ts = chrono::Utc::now().timestamp();
            vec![
                ("X-AppId", self.cred.id.clone()),
                ("X-Timestamp", ts.to_string()),
                ("X-Signature", signature(&self.cred.id, ts, path, &self.cred.secret)),
            ]
        };
        let body = self.http.get_text_with(&url, headers, max_bytes).await?;
        check(&body)?;
        Ok(body)
    }

    /// 按 Bangumi 条目 ID 取弹弹play的番剧详情（映射由弹弹play人工维护）；没有对应条目时返回占位内容
    pub async fn bangumi_by_bgmtv(&self, subject_id: i64) -> AppResult<String> {
        match self.get(&format!("/api/v2/bangumi/bgmtv/{subject_id}"), "", MAX_DETAIL_BYTES).await {
            Err(AppError::NotFound) => Ok(NOT_FOUND_BODY.to_owned()),
            other => other,
        }
    }

    /// 整集弹幕：带第三方关联弹幕，统一转为简体
    pub async fn comments(&self, episode_id: i64) -> AppResult<String> {
        self.get(&format!("/api/v2/comment/{episode_id}"), "?withRelated=true&chConvert=1", MAX_COMMENT_BYTES)
            .await
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Envelope {
    #[serde(default)]
    success: Option<bool>,
    #[serde(default)]
    error_code: Option<i64>,
}

/// 状态码 200 也可能是错误（`success: false`，如限流、签名错误）或跳转后的错误页：这些不能写进缓存，
/// 报错后由缓存层退回旧副本。条目不存在（errorCode 404）按「没有」处理
fn check(body: &str) -> AppResult<()> {
    let envelope: Envelope = serde_json::from_str(body).map_err(|_| AppError::Network("弹弹play返回的不是 JSON".into()))?;
    match (envelope.success, envelope.error_code) {
        (Some(false), Some(404)) => Err(AppError::NotFound),
        (Some(false), code) => Err(AppError::Network(format!("弹弹play返回错误（{}）", code.unwrap_or_default()))),
        _ => Ok(()),
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Episode {
    pub episode_id: i64,
    /// 剧集短标题，正片一般是纯数字，特别篇等会带字母
    #[serde(default)]
    pub episode_number: Option<String>,
    /// 本集上映时间（当地时间，不带时区）
    #[serde(default)]
    pub air_date: Option<String>,
}

#[derive(Deserialize)]
struct DetailResponse {
    #[serde(default)]
    bangumi: Option<Detail>,
}

#[derive(Deserialize)]
struct Detail {
    #[serde(default)]
    episodes: Option<Vec<Episode>>,
}

/// 番剧详情里的剧集列表；没有对应条目时为空
pub fn parse_episodes(body: &str) -> AppResult<Vec<Episode>> {
    let detail: DetailResponse = serde_json::from_str(body)?;
    Ok(detail.bangumi.and_then(|b| b.episodes).unwrap_or_default())
}

pub fn has_bangumi(body: &str) -> bool {
    serde_json::from_str::<DetailResponse>(body).is_ok_and(|d| d.bangumi.is_some())
}

/// 依次按候选集号找剧集短标题相同的一集（集号按数值比较，`01` 与 `1` 相同）
pub fn pick_episode<'e>(episodes: &'e [Episode], numbers: &[f64]) -> Option<&'e Episode> {
    numbers.iter().find_map(|n| {
        episodes
            .iter()
            .find(|e| e.episode_number.as_deref().and_then(|s| s.trim().parse::<f64>().ok()).is_some_and(|v| v == *n))
    })
}

#[derive(Deserialize)]
struct CommentResponse {
    #[serde(default)]
    comments: Option<Vec<RawComment>>,
}

#[derive(Deserialize)]
struct RawComment {
    #[serde(default)]
    p: Option<String>,
    #[serde(default)]
    m: Option<String>,
}

/// `p` 为「出现时间,模式,颜色,用户ID」；模式只认 1 滚动、4 底部、5 顶部，其余按滚动显示
pub fn parse_comments(body: &str) -> AppResult<Vec<Comment>> {
    let resp: CommentResponse = serde_json::from_str(body)?;
    Ok(resp
        .comments
        .unwrap_or_default()
        .into_iter()
        .filter_map(|c| {
            let text = c.m?.trim().to_owned();
            let p = c.p?;
            let mut parts = p.split(',');
            let time: f64 = parts.next()?.trim().parse().ok()?;
            if text.is_empty() || !time.is_finite() || time < 0.0 {
                return None;
            }
            let mode = parts
                .next()
                .and_then(|m| m.trim().parse::<u8>().ok())
                .filter(|m| matches!(m, 4 | 5))
                .unwrap_or(1);
            let color = parts.next().and_then(|c| c.trim().parse::<u32>().ok()).unwrap_or(0xFF_FF_FF) & 0xFF_FF_FF;
            Some(Comment {
                time,
                mode,
                color,
                text,
                source: Source::Dandan,
            })
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn signs_like_the_documented_algorithm() {
        // 与文档同一算法独立计算：sha256("app1" + "1700000000" + "/api/v2/comment/123450001" + "secret") 的标准 Base64
        let sig = signature("app1", 1_700_000_000, "/api/v2/comment/123450001", "secret");
        let expect = base64::engine::general_purpose::STANDARD.encode(Sha256::digest(b"app11700000000/api/v2/comment/123450001secret"));
        assert_eq!(sig, expect);
        assert_eq!(sig.len(), 44, "SHA-256 的 Base64 带一个填充符");
        assert!(sig.ends_with('='));
    }

    #[test]
    fn parses_episodes_and_missing_subjects() {
        let body = r#"{"success":true,"bangumi":{"episodes":[
            {"episodeId":180010001,"episodeNumber":"1","airDate":"2024-01-06T23:00:00"},
            {"episodeId":180010002,"episodeNumber":"02"},
            {"episodeId":180010003,"episodeNumber":"S1"}]}}"#;
        let eps = parse_episodes(body).unwrap();
        assert_eq!(eps.len(), 3);
        assert!(has_bangumi(body));
        assert_eq!(pick_episode(&eps, &[2.0]).unwrap().episode_id, 180010002);
        assert!(pick_episode(&eps, &[3.0]).is_none(), "特别篇的字母集号不参与数值匹配");
        assert_eq!(pick_episode(&eps, &[14.0, 1.0]).unwrap().episode_id, 180010001, "按候选顺序回退");
        assert!(parse_episodes(NOT_FOUND_BODY).unwrap().is_empty());
        assert!(!has_bangumi(NOT_FOUND_BODY));
        assert!(parse_episodes(r#"{"success":false,"errorCode":404}"#).unwrap().is_empty());
    }

    #[test]
    fn rejects_error_bodies_before_caching() {
        assert!(check(r#"{"count":1,"comments":[]}"#).is_ok());
        assert!(check(r#"{"success":true,"bangumi":null}"#).is_ok());
        assert!(matches!(check(r#"{"success":false,"errorCode":404}"#), Err(AppError::NotFound)));
        assert!(matches!(check(r#"{"success":false,"errorCode":429}"#), Err(AppError::Network(_))));
        assert!(matches!(check("<html>502</html>"), Err(AppError::Network(_))));
    }

    #[test]
    fn parses_comments_and_skips_broken_rows() {
        let body = r#"{"count":5,"comments":[
            {"cid":1,"p":"12.34,1,16777215,1001","m":"  前方高能  "},
            {"cid":2,"p":"5.00,5,16711680,1002","m":"顶部"},
            {"cid":3,"p":"6.5,7,255,x","m":"高级弹幕按滚动"},
            {"cid":4,"p":"bad","m":"坏时间"},
            {"cid":5,"p":"1.0,1,255,1","m":"   "}]}"#;
        let list = parse_comments(body).unwrap();
        assert_eq!(list.len(), 3);
        assert_eq!(
            list[0],
            Comment {
                time: 12.34,
                mode: 1,
                color: 0xFFFFFF,
                text: "前方高能".into(),
                source: Source::Dandan,
            }
        );
        assert_eq!(list[1].mode, 5);
        assert_eq!(list[1].color, 0xFF0000);
        assert_eq!(list[2].mode, 1);
        assert!(parse_comments(r#"{"count":0,"comments":null}"#).unwrap().is_empty());
    }
}
