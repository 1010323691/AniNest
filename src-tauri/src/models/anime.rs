use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AnimeSummary {
    pub id: i64,
    pub name: String,
    pub name_cn: String,
    pub cover: Option<String>,
    pub air_date: Option<String>,
    pub air_weekday: Option<u8>,
    pub score: Option<f64>,
    pub rank: Option<i64>,
    pub eps: Option<i64>,
    pub platform: Option<String>,
    /// 在看人数，用于热度排序
    pub popularity: i64,
    /// 精确放送信息（来自 bangumi-data，可能没有）
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub airing: Option<crate::providers::bangumi_data::Airing>,
}

impl AnimeSummary {
    pub fn display_name(&self) -> &str {
        if self.name_cn.trim().is_empty() { &self.name } else { &self.name_cn }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Episode {
    pub id: i64,
    pub sort: f64,
    pub ep: Option<f64>,
    pub name: String,
    pub name_cn: String,
    pub airdate: Option<String>,
    pub duration: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AnimeDetail {
    #[serde(flatten)]
    pub base: AnimeSummary,
    pub summary: String,
    pub tags: Vec<String>,
    /// 别名（简繁异写、罗马音等）
    pub aliases: Vec<String>,
    pub episodes: Vec<Episode>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CalendarDay {
    /// 1 = 周一 … 7 = 周日
    pub weekday: u8,
    pub items: Vec<AnimeSummary>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Page<T> {
    pub items: Vec<T>,
    pub total: i64,
    pub offset: i64,
    /// 下一页的起点（原始结果中的位置；结果经过筛选时不等于 offset + items 数）；没有更多时为空
    pub next_offset: Option<i64>,
}
