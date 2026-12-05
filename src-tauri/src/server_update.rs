//! 服务端版（Docker）的版本更新：与桌面版一样，网页弹窗提示新版本，用户点「立即更新」才更新。
//!
//! - 检查：查镜像仓库里当前容器所跟随的标签（`ANINEST_IMAGE`，默认 `ghcr.io/1010323691/aninest:latest`）现在指向的镜像，
//!   读它的版本标签 `org.opencontainers.image.version`，比运行中的版本新就提示。固定了版本号的标签自然不会提示。
//!   更新说明取 GitHub Release 正文（见 `providers::github_release`），同时写入缓存供升级后显示。
//! - 更新：调用 compose 里的更新器容器（Watchtower 社区版，HTTP API 模式），由它拉取新镜像、
//!   按原配置重建 AniNest 容器。AniNest 自己不接触 Docker，没有配置更新器时只提示手动更新的命令。
//!
//! 环境变量：`ANINEST_IMAGE`（容器所用镜像，镜像内默认 latest、compose 按 IMAGE 覆盖；未设置时不检查更新）、`ANINEST_UPDATER_URL`（如 `http://aninest-updater:8080`）、
//! `ANINEST_UPDATER_TOKEN`。

use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::core::host::Host;
use crate::core::{AppError, AppResult};
use crate::providers::github_release;

pub const IMAGE_ENV: &str = "ANINEST_IMAGE";
pub const UPDATER_URL_ENV: &str = "ANINEST_UPDATER_URL";
pub const UPDATER_TOKEN_ENV: &str = "ANINEST_UPDATER_TOKEN";

const VERSION_LABEL: &str = "org.opencontainers.image.version";
const MANIFEST_ACCEPT: &str = "application/vnd.oci.image.index.v1+json, application/vnd.oci.image.manifest.v1+json, \
     application/vnd.docker.distribution.manifest.list.v2+json, application/vnd.docker.distribution.manifest.v2+json";

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateInfo {
    version: String,
    current_version: String,
    notes: Option<String>,
    notes_i18n: Option<serde_json::Value>,
    date: Option<String>,
    /// 配置了更新器，可以在网页上一键更新；否则界面提示手动更新的命令
    can_install: bool,
}

#[derive(Deserialize)]
struct Token {
    token: String,
}

/// 镜像清单：多架构时是索引（`manifests`），单架构时直接给出配置（`config`）
#[derive(Deserialize)]
struct Manifest {
    config: Option<Descriptor>,
    #[serde(default)]
    manifests: Vec<Descriptor>,
}

#[derive(Deserialize)]
struct Descriptor {
    digest: String,
    platform: Option<Platform>,
}

#[derive(Deserialize)]
struct Platform {
    architecture: String,
    os: String,
}

#[derive(Deserialize)]
struct ImageConfig {
    config: Option<ImageConfigInner>,
}

#[derive(Deserialize)]
struct ImageConfigInner {
    /// 没打标签的镜像这里可能是 null
    #[serde(rename = "Labels", default)]
    labels: Option<std::collections::HashMap<String, String>>,
}

/// 更新器 `/v1/update` 的响应摘要
#[derive(Deserialize)]
struct UpdateReport {
    summary: Option<UpdateSummary>,
}

#[derive(Deserialize)]
struct UpdateSummary {
    #[serde(default)]
    failed: u64,
    /// 拉取或检查镜像出错时 Watchtower 记为 skipped
    #[serde(default)]
    skipped: u64,
}

/// 后台更新请求的最终错误（5 秒后才失败的也记在这里），网页在更新中轮询 [`install_status`] 取它
static LAST_ERROR: std::sync::Mutex<Option<serde_json::Value>> = std::sync::Mutex::new(None);

/// 数字版本号比较：`0.10.0` 大于 `0.9.3`；预发布后缀（`-beta` 等）不算新版本
fn is_newer(candidate: &str, current: &str) -> bool {
    let parse = |v: &str| -> Option<Vec<u64>> {
        let v = v.trim().trim_start_matches('v');
        if v.contains('-') {
            return None;
        }
        v.split('.').map(|p| p.parse().ok()).collect()
    };
    match (parse(candidate), parse(current)) {
        (Some(a), Some(b)) => a > b,
        _ => false,
    }
}

fn updater() -> Option<(String, String)> {
    let url = std::env::var(UPDATER_URL_ENV).ok().filter(|s| !s.trim().is_empty())?;
    let token = std::env::var(UPDATER_TOKEN_ENV).unwrap_or_default();
    Some((url.trim_end_matches('/').to_owned(), token))
}

/// 把 `ghcr.io/owner/name:tag` 拆成（仓库路径，标签）；只支持 GHCR，其他仓库返回 None
fn parse_image(image: &str) -> Option<(String, String)> {
    let rest = image.trim().strip_prefix("ghcr.io/")?;
    let (repo, tag) = match rest.rsplit_once(':') {
        Some((r, t)) if !t.contains('/') => (r, t),
        _ => (rest, "latest"),
    };
    (!repo.is_empty() && !repo.contains('@')).then(|| (repo.to_lowercase(), tag.to_owned()))
}

/// Docker 的架构名
fn docker_arch() -> &'static str {
    match std::env::consts::ARCH {
        "x86_64" => "amd64",
        "aarch64" => "arm64",
        other => other,
    }
}

/// 查镜像仓库里这个标签现在对应的版本号（公开镜像，匿名令牌即可）
async fn remote_version(host: &Host, repo: &str, tag: &str) -> AppResult<Option<String>> {
    let token_url = format!("https://ghcr.io/token?scope=repository:{repo}:pull");
    let token: Token = serde_json::from_str(&host.http.get_text(&token_url).await?)?;
    let get = |path: String| {
        let token = token.token.clone();
        async move {
            host.http
                .get_text_bearer(&format!("https://ghcr.io/v2/{repo}/{path}"), &token, MANIFEST_ACCEPT)
                .await
        }
    };
    let mut manifest: Manifest = serde_json::from_str(&get(format!("manifests/{tag}")).await?)?;
    if manifest.config.is_none() {
        // 多架构索引：挑本机架构的那份清单
        let Some(digest) = manifest
            .manifests
            .iter()
            .find(|m| m.platform.as_ref().is_some_and(|p| p.os == "linux" && p.architecture == docker_arch()))
            .map(|m| m.digest.clone())
        else {
            return Ok(None);
        };
        manifest = serde_json::from_str(&get(format!("manifests/{digest}")).await?)?;
    }
    let Some(config) = manifest.config else { return Ok(None) };
    let config: ImageConfig = serde_json::from_str(&get(format!("blobs/{}", config.digest)).await?)?;
    Ok(config.config.and_then(|c| c.labels).and_then(|l| l.get(VERSION_LABEL).cloned()))
}

/// 有可更新的新版本时返回版本信息
pub async fn check(host: &Host) -> AppResult<Option<UpdateInfo>> {
    let current = env!("CARGO_PKG_VERSION");
    // 没有 ANINEST_IMAGE 说明不是用官方镜像运行（如直接运行可执行文件），不检查更新
    let Some(image) = std::env::var(IMAGE_ENV).ok().filter(|s| !s.trim().is_empty()) else {
        return Ok(None);
    };
    let Some((repo, tag)) = parse_image(&image) else {
        return Err(AppError::conflict_t("updateSelfBuilt", "自行构建的镜像不检查更新，升级请拉取新源码后重新构建"));
    };
    let Some(version) = remote_version(host, &repo, &tag).await? else {
        return Ok(None);
    };
    if !is_newer(&version, current) {
        return Ok(None);
    }
    // 更新说明只是锦上添花：取不到也照样提示新版本
    crate::notify::emit(crate::notify::Event::UpdateAvailable { version: version.clone() });
    let release = github_release::for_version(&host.http, &version).await;
    Ok(Some(UpdateInfo {
        current_version: current.to_owned(),
        notes: None,
        notes_i18n: release.as_ref().and_then(|r| r.notes_json()),
        date: release.and_then(|r| r.date),
        version,
        can_install: updater().is_some(),
    }))
}

/// 让更新器拉取新镜像并重建本容器。更新器会先停掉本容器，所以请求通常等不到响应：
/// 几秒内没有报错就当作已开始更新，界面等服务恢复后自动刷新。
pub async fn install() -> AppResult<()> {
    let (url, token) =
        updater().ok_or_else(|| AppError::conflict_t("updaterMissing", "没有配置更新器，请用 docker compose pull && docker compose up -d 手动更新"))?;
    tracing::info!("请求更新器拉取新镜像并重建容器");
    // 更新器在 compose 内网，不走设置里的代理
    let client = reqwest::Client::builder()
        .no_proxy()
        .timeout(Duration::from_secs(30 * 60))
        .build()
        .map_err(|e| AppError::Platform(format!("更新组件初始化失败：{e}")))?;
    let request = client.post(format!("{url}/v1/update")).bearer_auth(token);
    let (tx, rx) = tokio::sync::oneshot::channel();
    // 放到后台任务：本函数先返回，请求在容器被停掉前一直保持
    if let Ok(mut e) = LAST_ERROR.lock() {
        *e = None;
    }
    tokio::spawn(async move {
        let result = match request.send().await {
            Ok(resp) if resp.status().is_success() => {
                // 能收到响应说明本容器没被重建：要么没有新镜像，要么更新失败
                let failed = resp
                    .json::<UpdateReport>()
                    .await
                    .ok()
                    .and_then(|r| r.summary)
                    .is_some_and(|s| s.failed + s.skipped > 0);
                Err(if failed {
                    AppError::Localized {
                        code: "platform",
                        key: "updaterFailed",
                        message: "拉取镜像或重建容器失败，请查看 aninest-updater 容器的日志".into(),
                    }
                } else {
                    AppError::conflict_t("updaterNoImage", "更新器没有找到新镜像，请稍后再试")
                })
            }
            Ok(resp) if resp.status() == reqwest::StatusCode::TOO_MANY_REQUESTS => Err(AppError::conflict_t("updaterBusy", "更新已在进行中")),
            Ok(resp) if resp.status() == reqwest::StatusCode::UNAUTHORIZED => Err(AppError::Localized {
                code: "platform",
                key: "updaterToken",
                message: "更新器拒绝了请求：UPDATER_TOKEN 不一致".into(),
            }),
            Ok(resp) => Err(AppError::Platform(format!("更新器返回错误（{}）", resp.status()))),
            Err(e) if e.is_connect() => Err(AppError::Localized {
                code: "platform",
                key: "updaterUnreachable",
                message: "连不上更新器，请确认 aninest-updater 容器在运行".into(),
            }),
            Err(e) => Err(AppError::Platform(format!("请求更新器失败：{e}"))),
        };
        if let Err(e) = &result {
            tracing::warn!(error = %e, "更新未完成");
            if let Ok(mut last) = LAST_ERROR.lock() {
                *last = serde_json::to_value(e).ok();
            }
        }
        let _ = tx.send(result);
    });
    match tokio::time::timeout(Duration::from_secs(5), rx).await {
        Ok(Ok(result)) => result,
        // 5 秒内没有结果：更新器正在拉取镜像
        _ => Ok(()),
    }
}

/// 上一次「立即更新」后来失败的原因（序列化的 [`AppError`]，界面按语言翻译）；仍在进行或已成功（容器重建后此进程已不在）时为 None
pub fn install_status() -> Option<serde_json::Value> {
    LAST_ERROR.lock().ok().and_then(|e| e.clone())
}

#[cfg(test)]
mod tests {
    use super::{is_newer, parse_image};

    #[test]
    fn parses_images() {
        assert_eq!(
            parse_image("ghcr.io/1010323691/aninest:latest"),
            Some(("1010323691/aninest".into(), "latest".into()))
        );
        assert_eq!(parse_image("ghcr.io/1010323691/AniNest"), Some(("1010323691/aninest".into(), "latest".into())));
        assert_eq!(parse_image("ghcr.io/a/b:0.2.0"), Some(("a/b".into(), "0.2.0".into())));
        assert_eq!(parse_image("aninest:local"), None);
        assert_eq!(parse_image("docker.io/a/b:1"), None);
    }

    #[test]
    fn compares_versions() {
        assert!(is_newer("0.2.1", "0.2.0"));
        assert!(is_newer("0.10.0", "0.9.3"));
        assert!(is_newer("v1.0.0", "0.9.9"));
        assert!(!is_newer("0.2.0", "0.2.0"));
        assert!(!is_newer("0.1.9", "0.2.0"));
        assert!(!is_newer("0.3.0-beta", "0.2.0"));
        assert!(!is_newer("garbage", "0.2.0"));
    }
}
