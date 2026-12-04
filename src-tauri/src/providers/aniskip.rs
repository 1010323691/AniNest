//! AniSkip：社区众包的片头片尾时间（<https://api.aniskip.com>），按 MAL 条目 ID、集号与片源时长查询。
//!
//! 只作补充：查不到、对不上或不可信时没有跳过入口，播放不受影响。见 ADR 0007。

use serde::{Deserialize, Serialize};

use super::http::Http;
use crate::core::{AppError, AppResult};

const API: &str = "https://api.aniskip.com/v2/skip-times";
/// 提交时的片源时长与本地文件相差超过这么多秒，时间点多半错位，不用
pub const MAX_LENGTH_DIFF: f64 = 5.0;
/// 片头片尾的合理长度（秒）
const MIN_SPAN: f64 = 10.0;
const MAX_SPAN: f64 = 180.0;

/// 一集的片头、片尾区间（秒）
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SkipTimes {
    pub op: Option<(f64, f64)>,
    pub ed: Option<(f64, f64)>,
}

#[derive(Deserialize)]
struct Raw {
    #[serde(default)]
    results: Vec<RawResult>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawResult {
    interval: RawInterval,
    skip_type: String,
    #[serde(default)]
    episode_length: f64,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawInterval {
    start_time: f64,
    end_time: f64,
}

/// 查询地址；时长取整到秒（AniSkip 按它挑时长最接近的提交）
pub fn url(mal_id: u64, episode: u32, length: u32) -> String {
    format!("{API}/{mal_id}/{episode}?types[]=op&types[]=ed&episodeLength={length}")
}

/// 请求一集的原始结果：`Ok(None)` 表示没有这一集的数据
pub async fn fetch(http: &Http, mal_id: u64, episode: u32, length: u32) -> AppResult<Option<String>> {
    match http.get_text(&url(mal_id, episode, length)).await {
        Ok(body) => Ok(Some(body)),
        Err(AppError::NotFound) => Ok(None),
        Err(e) => Err(e),
    }
}

/// 从原始结果里挑出与本地片源对得上的片头、片尾
pub fn parse(body: &str, length: f64) -> SkipTimes {
    let Ok(raw) = serde_json::from_str::<Raw>(body) else {
        return SkipTimes::default();
    };
    let pick = |kind: &str| {
        raw.results
            .iter()
            .filter(|r| r.skip_type == kind)
            .filter(|r| r.episode_length > 0.0 && (r.episode_length - length).abs() <= MAX_LENGTH_DIFF)
            .map(|r| (r.interval.start_time.max(0.0), r.interval.end_time.min(length)))
            .find(|(s, e)| (MIN_SPAN..=MAX_SPAN).contains(&(e - s)))
    };
    SkipTimes {
        op: pick("op"),
        ed: pick("ed"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const BODY: &str = r#"{"found":true,"results":[
      {"interval":{"startTime":116.748,"endTime":206.748},"skipType":"op","skipId":"a","episodeLength":1510.092},
      {"interval":{"startTime":1417.135,"endTime":1507.135},"skipType":"ed","skipId":"b","episodeLength":1510.102},
      {"interval":{"startTime":0,"endTime":3},"skipType":"op","skipId":"c","episodeLength":1510.0}
    ],"message":"Successfully found skip times","statusCode":200}"#;

    #[test]
    fn picks_intervals_matching_the_local_file() {
        let t = parse(BODY, 1510.0);
        assert_eq!(t.op, Some((116.748, 206.748)));
        assert_eq!(t.ed, Some((1417.135, 1507.135)));
        // 片源时长差太多：不用
        assert_eq!(parse(BODY, 1420.0), SkipTimes::default());
        // 终点超出文件时长时截到末尾
        assert_eq!(parse(BODY, 1506.0).ed, Some((1417.135, 1506.0)));
        assert_eq!(parse("not json", 1510.0), SkipTimes::default());
    }

    #[test]
    fn query_url_rounds_length() {
        assert_eq!(
            url(52991, 3, 1420),
            "https://api.aniskip.com/v2/skip-times/52991/3?types[]=op&types[]=ed&episodeLength=1420"
        );
    }
}
