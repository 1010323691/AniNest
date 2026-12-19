pub mod anilist;
pub mod aniskip;
pub mod bangumi;
pub mod bangumi_data;
pub mod github_release;
pub mod http;
pub mod page_site;
pub mod release_parser;
pub mod rss;
pub mod sites;
pub mod source;

/// 访问真实网络的冒烟测试，默认忽略：`cargo test -- --ignored live_`
#[cfg(test)]
pub(crate) mod live_tests {
    use std::sync::Arc;

    use super::bangumi::Bangumi;
    use super::http::Http;
    use super::sites::{SiteKind, SiteSearch};
    use super::source::{FeedLocator, SourceProvider};
    use crate::config::NetworkSettings;

    pub(crate) async fn http() -> (tempfile::TempDir, Arc<Http>) {
        let tmp = tempfile::tempdir().expect("tmp");
        let db = crate::database::connect(&tmp.path().join("t.db")).await.expect("db");
        (tmp, Arc::new(Http::new(&NetworkSettings::default(), db).expect("http")))
    }

    /// 资源站由环境变量给出（逗号分隔的站点链接），仓库里不写站点地址：
    /// `LIVE_SITES=<站点链接,...> cargo test --lib -- --ignored live_ --nocapture`
    fn live_sites_env() -> Vec<String> {
        std::env::var("LIVE_SITES")
            .map(|v| v.split(',').map(str::to_owned).collect())
            .unwrap_or_default()
    }

    #[tokio::test]
    #[ignore]
    async fn live_bangumi_and_page_site() {
        let (_tmp, http) = http().await;
        let bgm = Bangumi::new(http.clone());
        let cal = bgm.calendar(super::bangumi::Fetch::Refresh).await.expect("calendar").data;
        assert_eq!(cal.len(), 7);
        let season = bgm.season(2026, 4, super::bangumi::Fetch::Refresh).await.expect("season").data;
        assert!(!season.is_empty());
        let found = bgm.search("学生会也有洞", 0, false).await.expect("search");
        assert!(found.items.iter().any(|a| a.id == 554779));
        let detail = bgm.detail(554779).await.expect("detail");
        assert!(!detail.episodes.is_empty());

        let search = SiteSearch::new(http);
        for link in live_sites_env() {
            let site = search.detect(&link).await.expect("detect").site;
            if site.kind != SiteKind::BangumiPage {
                continue;
            }
            let page = search.page_site(&site);
            let loc = page.locate(554779, &["学生会也有洞！"], None).await.expect("locate");
            assert!(matches!(loc, FeedLocator::Feed(ref u) if u.contains("bangumiId=")), "{loc:?}");
            let items = page.fetch(&loc).await.expect("fetch");
            assert!(!items.is_empty());
            println!("{} items={} first={}", site.name, items.len(), items[0].title);
        }
    }

    #[tokio::test]
    #[ignore]
    async fn live_sites() {
        let (_tmp, http) = http().await;
        let search = SiteSearch::new(http);
        for link in live_sites_env() {
            let detected = match search.detect(&link).await {
                Ok(d) => d,
                Err(e) => {
                    println!("{link:<40} 识别失败 {e}");
                    continue;
                }
            };
            let site = detected.site;
            let kw = if site.original_name { "Frieren" } else { "芙莉莲" };
            match search.search(&site, kw).await {
                Ok(items) => {
                    let hashes = items.iter().filter(|i| i.info_hash.is_some()).count();
                    let sizes = items.iter().filter(|i| i.size.is_some()).count();
                    let bgm = items.iter().filter(|i| i.bgm_id.is_some()).count();
                    println!(
                        "{:<24} {:?} {} items={:<4} hash={:<4} size={:<4} bgm={:<4}",
                        site.id,
                        site.kind,
                        site.url,
                        items.len(),
                        hashes,
                        sizes,
                        bgm
                    );
                }
                Err(e) => println!("{:<24} ERROR {e}", site.id),
            }
        }
    }
}
