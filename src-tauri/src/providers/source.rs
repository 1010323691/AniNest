//! 订阅源抽象。新增订阅源只需实现 `SourceProvider`，订阅逻辑不依赖具体站点。

use std::sync::Arc;

use async_trait::async_trait;

use super::http::Http;
use super::rss::{FeedItem, parse_feed};
use crate::core::{AppError, AppResult};

/// 订阅源对某部番剧的定位结果。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FeedLocator {
    /// 精确的番剧级 RSS
    Feed(String),
    /// 退化为关键字搜索
    Keyword(String),
}

#[async_trait]
pub trait SourceProvider: Send + Sync {
    /// 根据 Bangumi 条目定位该番剧的 RSS；找不到精确匹配时返回关键字搜索。
    /// `hint` 是已知的站内番剧 ID（来自补充数据），先试它，核对不上再搜索。
    async fn locate(&self, bangumi_id: i64, names: &[&str], hint: Option<&str>) -> AppResult<FeedLocator>;

    async fn fetch(&self, locator: &FeedLocator) -> AppResult<Vec<FeedItem>>;
}

/// 用户自定义 RSS 地址。
pub struct CustomRss {
    http: Arc<Http>,
}

impl CustomRss {
    pub fn new(http: Arc<Http>) -> Self {
        Self { http }
    }

    pub async fn fetch(&self, url: &str) -> AppResult<Vec<FeedItem>> {
        validate_feed_url(url)?;
        let body = self.http.get_text(url).await?;
        parse_feed(&body)
    }
}

pub fn validate_feed_url(url: &str) -> AppResult<()> {
    let parsed = url::Url::parse(url).map_err(|_| AppError::validation("feedUrl", "RSS 地址格式无效"))?;
    if !matches!(parsed.scheme(), "http" | "https") || parsed.host_str().is_none() {
        return Err(AppError::validation("feedUrl", "RSS 地址需以 http:// 或 https:// 开头"));
    }
    Ok(())
}
