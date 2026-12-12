//! 应用设置。所有字段都有默认值（`#[serde(default)]`），新增字段不会破坏旧数据。
//! 前端只把「常用」字段放在主设置页，其余位于默认折叠的「高级」区域。

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::core::{AppError, AppResult};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(default, rename_all = "camelCase")]
pub struct Settings {
    pub general: GeneralSettings,
    pub storage: StorageSettings,
    pub download: DownloadSettings,
    pub subscription: SubscriptionSettings,
    pub player: PlayerSettings,
    pub network: NetworkSettings,
    pub diagnostics: DiagnosticsSettings,
    pub notification: NotificationSettings,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum Language {
    #[default]
    #[serde(rename = "zh-CN")]
    ZhCn,
    #[serde(rename = "en-US")]
    EnUs,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum Theme {
    Dark,
    Light,
    #[default]
    System,
}

/// 宿主的业务模式：资源库模式按订阅自动下载入库；在线追番模式只在播放时临时下载当前集，不新建资源库下载
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum WatchMode {
    #[default]
    Library,
    Online,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct GeneralSettings {
    pub language: Language,
    pub theme: Theme,
    pub launch_at_login: bool,
    /// 关闭窗口时最小化到托盘，继续在后台追番。
    pub minimize_to_tray: bool,
    /// 业务模式（与桌面版的本地一体 / 远程客户端无关，随宿主保存）
    pub watch_mode: WatchMode,
    /// 在线选源时自动探测速率
    pub auto_probe: bool,
    /// 播放稳定后只预取同字幕组的下一集
    pub prefetch_next: bool,
    /// 同时探测的资源数，0 表示全部同时测速
    pub probe_concurrency: u32,
}

impl Default for GeneralSettings {
    fn default() -> Self {
        Self {
            language: Language::ZhCn,
            theme: Theme::System,
            launch_at_login: false,
            minimize_to_tray: true,
            watch_mode: if cfg!(target_os = "android") { WatchMode::Online } else { WatchMode::Library },
            auto_probe: true,
            prefetch_next: true,
            probe_concurrency: if cfg!(target_os = "android") { 2 } else { 0 },
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub enum OrganizeMode {
    /// 优先硬链接，跨磁盘时安全复制；不影响做种。
    #[default]
    HardlinkFirst,
    /// 始终复制。
    Copy,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct StorageSettings {
    pub download_dir: PathBuf,
    pub library_dir: PathBuf,
    pub organize_mode: OrganizeMode,
    /// 目录已由用户保存或确认（或从旧版本继承）。新安装的默认值只是建议路径，确认前不自动下载。
    /// 旧版本保存的设置没有这个字段，读取时视为已确认（见 `config::store::load_settings`）
    pub dirs_confirmed: bool,
}

impl Default for StorageSettings {
    fn default() -> Self {
        // NAS / Docker 用 `ANINEST_MEDIA_DIR` 指定媒体根目录（下载与媒体库放在同一挂载点下，才能用硬链接整理）
        let base = match std::env::var_os("ANINEST_MEDIA_DIR").filter(|d| !d.is_empty()) {
            Some(dir) => std::path::PathBuf::from(dir),
            None => dirs::video_dir().or_else(dirs::home_dir).unwrap_or_else(std::env::temp_dir).join("AniNest"),
        };
        Self {
            download_dir: base.join("Downloads"),
            library_dir: base.join("Anime"),
            organize_mode: OrganizeMode::default(),
            dirs_confirmed: false,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct DownloadSettings {
    /// KiB/s，0 表示不限速。
    pub max_download_kib: u32,
    /// KiB/s，0 表示不限速。
    pub max_upload_kib: u32,
    pub max_active_downloads: u32,
    pub seed_after_complete: bool,
    /// 分享率达到该值后停止做种，0 表示不限
    pub seed_ratio_limit: f64,
    /// 做种时长达到该值（分钟）后停止做种，0 表示不限
    pub seed_time_limit_minutes: u32,
    /// 停止做种后删除下载目录里的副本（已整理进媒体库的任务才删；硬链接时媒体库文件不受影响）
    pub delete_after_seeding: bool,
    /// BT 监听端口（TCP 与 uTP 共用），0 表示随机。设置了 `ANINEST_BT_PORT`（Docker 版）时以它为准
    pub listen_port: u16,
    /// 合集只下载媒体库里还没有的集，并跳过 NCOP / NCED / CM / PV 等附带视频
    pub skip_unneeded_files: bool,
}

impl DownloadSettings {
    pub const DEFAULT_LISTEN_PORT: u16 = 6881;
    pub const MAX_SEED_RATIO: f64 = 100.0;

    /// 实际使用的监听端口：Docker 版由 `ANINEST_BT_PORT` 指定（必须与容器端口映射一致），优先于设置
    pub fn effective_listen_port(&self) -> u16 {
        env_listen_port().unwrap_or(self.listen_port)
    }

    /// 设置了分享率或做种时长上限
    pub fn has_seed_limit(&self) -> bool {
        self.seed_ratio_limit > 0.0 || self.seed_time_limit_minutes > 0
    }
}

/// `ANINEST_BT_PORT`：Docker 版的 BT 端口，容器内外端口相同
pub fn env_listen_port() -> Option<u16> {
    std::env::var("ANINEST_BT_PORT").ok().and_then(|p| p.trim().parse().ok())
}

impl Default for DownloadSettings {
    fn default() -> Self {
        Self {
            max_download_kib: 0,
            max_upload_kib: 0,
            max_active_downloads: 3,
            seed_after_complete: true,
            seed_ratio_limit: 0.0,
            seed_time_limit_minutes: 0,
            delete_after_seeding: false,
            listen_port: Self::DEFAULT_LISTEN_PORT,
            skip_unneeded_files: true,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum Resolution {
    #[serde(rename = "2160p")]
    P2160,
    #[default]
    #[serde(rename = "1080p")]
    P1080,
    #[serde(rename = "720p")]
    P720,
    #[serde(rename = "any")]
    Any,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum SubtitleLanguage {
    #[default]
    #[serde(rename = "zh-Hans")]
    ZhHans,
    #[serde(rename = "zh-Hant")]
    ZhHant,
    #[serde(rename = "any")]
    Any,
}

/// 选种方式：自动挑最优种（下载不动跨组换种），或追番时由用户指定字幕组与版本（只用该组）
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum SelectionMode {
    #[default]
    #[serde(rename = "auto")]
    Auto,
    #[serde(rename = "pinnedGroup")]
    PinnedGroup,
}

/// 字幕降级档位：另一种中文，或未标注字幕（生肉、日语等）
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum SubtitleFallback {
    #[serde(rename = "zh-Hans")]
    ZhHans,
    #[serde(rename = "zh-Hant")]
    ZhHant,
    #[serde(rename = "unknown")]
    Unknown,
}

impl SubtitleFallback {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::ZhHans => "zh-Hans",
            Self::ZhHant => "zh-Hant",
            Self::Unknown => "unknown",
        }
    }
}

impl Resolution {
    /// 资源标题解析出的清晰度写法；`Any` 为 `None`
    pub fn as_str(self) -> Option<&'static str> {
        match self {
            Self::P2160 => Some("2160p"),
            Self::P1080 => Some("1080p"),
            Self::P720 => Some("720p"),
            Self::Any => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct SubscriptionSettings {
    pub preferred_resolution: Resolution,
    /// 没有首选清晰度的版本时，依次接受的清晰度（按顺序）；为空则只要首选
    pub resolution_fallback: Vec<Resolution>,
    pub subtitle_language: SubtitleLanguage,
    /// 没有首选字幕语言的版本时，依次接受的字幕（按顺序）；为空则只要首选
    pub subtitle_fallback: Vec<SubtitleFallback>,
    pub refresh_interval_minutes: u32,
    /// 资源来源：某个资源站的 ID，或 `all` 表示全部资源站（去重合并）
    pub source: String,
    /// 用户添加的资源站
    pub sites: Vec<crate::providers::sites::Site>,
    /// 新集首次出现后等待更好版本的时间（分钟），0 表示立即选择
    pub wait_minutes: u32,
    /// 旧设置：允许选择未标注字幕的资源。已并入 `subtitle_fallback`，为真时视同降级顺序末尾有「未标注」
    pub allow_unknown_subtitle: bool,
    /// 下载停滞换源的监测周期（分钟）：下载中的任务在一个周期内进度增加不足 [`Self::switch_min_progress`] 时，
    /// 追加同一集符合要求的其他版本并行下载（每集只换一次）
    pub switch_window_minutes: u32,
    /// 一个监测周期内至少应增加的进度（百分点）
    pub switch_min_progress: u32,
    /// 自动洗版：一周内且尚未观看的集，出现明显更好的版本时自动替换（同组修正版不换）
    pub auto_upgrade: bool,
    /// 资源库自动选源、洗版与停滞换源前实测下载速度。
    pub speed_selection: bool,
    /// 全局排除词：对所有订阅生效，与单部番的排除词合并；写法同单部番（逗号或空格分隔，`/…/` 为正则）
    pub exclude_words: String,
    /// 选种方式：指定字幕组时点追番先弹窗选字幕组与版本
    pub selection_mode: SelectionMode,
}

impl SubscriptionSettings {
    /// 本次要搜索的资源站：选中的单个站点，或全部启用的资源站（番剧页型在前，其余按添加顺序）
    pub fn selected_sites(&self) -> Vec<&crate::providers::sites::Site> {
        use crate::providers::sites::SiteKind;
        if let Some(one) = self.sites.iter().find(|s| s.id == self.source && s.enabled) {
            return vec![one];
        }
        let mut list: Vec<_> = self.sites.iter().filter(|s| s.enabled).collect();
        list.sort_by_key(|s| s.kind != SiteKind::BangumiPage);
        list
    }

    pub const MIN_REFRESH_MINUTES: u32 = 10;
    pub const MAX_REFRESH_MINUTES: u32 = 24 * 60;
    pub const MAX_WAIT_MINUTES: u32 = 24 * 60;
    pub const MIN_SWITCH_WINDOW_MINUTES: u32 = 1;
    pub const MAX_SWITCH_WINDOW_MINUTES: u32 = 24 * 60;
    pub const MAX_SWITCH_MIN_PROGRESS: u32 = 100;
}

impl Default for SubscriptionSettings {
    fn default() -> Self {
        Self {
            preferred_resolution: Resolution::P1080,
            resolution_fallback: Vec::new(),
            subtitle_language: SubtitleLanguage::ZhHans,
            subtitle_fallback: Vec::new(),
            refresh_interval_minutes: 30,
            source: crate::providers::sites::ALL.to_owned(),
            sites: Vec::new(),
            wait_minutes: 60,
            allow_unknown_subtitle: false,
            switch_window_minutes: 10,
            switch_min_progress: 20,
            auto_upgrade: true,
            speed_selection: true,
            exclude_words: String::new(),
            selection_mode: SelectionMode::Auto,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct PlayerSettings {
    pub auto_play_next: bool,
    pub resume_playback: bool,
    pub hardware_decoding: bool,
    /// 有片头片尾时间时自动跳过；关闭时只显示跳过按钮或提示（见 ADR 0007）
    pub auto_skip: bool,
    /// 2× 插帧（RIFE ncnn Vulkan，仅 Windows，需先下载插帧运行环境），见 docs/dev/design/video-interpolation.md
    pub interpolation: bool,
    /// 插帧的处理高度：片源更高时只在这个高度上生成中间帧，原始帧保持原画
    pub interpolation_height: InterpolationHeight,
    /// 中间帧后处理（C+）：静止像素保留原画（硬字幕、台标不被拖动）+ 降分辨率时补回低运动区细节
    pub interpolation_enhance: bool,
    /// 超分：AMD FSR 1（EASU 放大 + RCAS 锐化）着色器，只在画面需要放大时生效
    pub upscale: bool,
    pub upscale_sharpness: UpscaleSharpness,
}

impl Default for PlayerSettings {
    fn default() -> Self {
        Self {
            auto_play_next: true,
            resume_playback: true,
            hardware_decoding: true,
            auto_skip: false,
            interpolation: false,
            interpolation_height: InterpolationHeight::P720,
            interpolation_enhance: true,
            upscale: false,
            upscale_sharpness: UpscaleSharpness::Medium,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum InterpolationHeight {
    #[serde(rename = "540")]
    P540,
    #[default]
    #[serde(rename = "720")]
    P720,
    #[serde(rename = "1080")]
    P1080,
    /// 始终按原分辨率（独显）
    #[serde(rename = "source")]
    Source,
}

impl InterpolationHeight {
    /// 传给插帧脚本的处理高度上限，0 表示原分辨率
    pub fn pixels(self) -> u32 {
        match self {
            Self::P540 => 540,
            Self::P720 => 720,
            Self::P1080 => 1080,
            Self::Source => 0,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum UpscaleSharpness {
    Low,
    #[default]
    Medium,
    High,
}

impl UpscaleSharpness {
    /// FSR RCAS 着色器参数 SHARP：0 最锐，每加 1 锐化强度减半（着色器允许 0–2，默认 0.25）
    pub fn shader_value(self) -> f32 {
        match self {
            Self::Low => 1.0,
            Self::Medium => 0.25,
            Self::High => 0.0,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct NetworkSettings {
    /// 空字符串表示直连。支持 http / https / socks5 / socks5h。
    pub proxy_url: String,
    /// 官方 Bangumi 接口连不上时改用的备用数据源（中国大陆无法直连 bgm.tv）
    pub bangumi_mirror: BangumiMirror,
    /// 自定义备用源的接口地址，仅 `bangumi_mirror` 为 `Custom` 时使用
    pub bangumi_api_url: String,
    /// 自定义备用源的图片地址，留空则图片仍走官方
    pub bangumi_image_url: String,
    /// 搜索结果也包含 Bangumi 的 WEB 类条目（网络首播的番剧，混有大量欧美、儿童动画等），默认关闭；
    /// 开启后也只在搜索里出现，不进季度页与放送表
    pub bangumi_web: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum BangumiMirror {
    #[default]
    Off,
    BgmLat,
    Anibt,
    Custom,
}

/// 备用数据源解析后的地址（不带末尾斜杠）
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MirrorHosts {
    pub api: String,
    /// `None` 表示图片仍走官方
    pub image: Option<String>,
}

impl NetworkSettings {
    pub fn mirror_hosts(&self) -> Option<MirrorHosts> {
        let (api, image) = match self.bangumi_mirror {
            BangumiMirror::Off => return None,
            BangumiMirror::BgmLat => ("https://api.bgm.lat", "https://lain.bgm.lat"),
            BangumiMirror::Anibt => ("https://bgmapi.anibt.net", "https://bgmimg.anibt.net"),
            BangumiMirror::Custom => (self.bangumi_api_url.as_str(), self.bangumi_image_url.as_str()),
        };
        let api = api.trim_end_matches('/');
        let image = image.trim_end_matches('/');
        (!api.is_empty()).then(|| MirrorHosts {
            api: api.to_owned(),
            image: (!image.is_empty()).then(|| image.to_owned()),
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum LogLevel {
    Error,
    Warn,
    #[default]
    Info,
    Debug,
    Trace,
}

impl LogLevel {
    /// debug / trace：日志量大，需要自动回落
    pub fn is_verbose(self) -> bool {
        matches!(self, Self::Debug | Self::Trace)
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Error => "error",
            Self::Warn => "warn",
            Self::Info => "info",
            Self::Debug => "debug",
            Self::Trace => "trace",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct DiagnosticsSettings {
    pub log_level: LogLevel,
    /// 切到 debug / trace 的时间（Unix 秒），由后端维护：详细日志 24 小时后自动回到 info，避免日志无限增长
    pub verbose_since: Option<i64>,
}

/// 通知：按事件开关，推送到启用的渠道（见 [`crate::notify`]）。渠道凭据（令牌、密钥）
/// 与代理密码一样放在系统凭据存储，不写入数据库，界面只看到掩码。
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct NotificationSettings {
    pub events: NotificationEvents,
    /// 桌面系统通知（Windows / macOS 通知中心）；服务端版没有
    pub system: SystemChannel,
    pub telegram: TelegramChannel,
    pub bark: BarkChannel,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct NotificationEvents {
    /// 新集下载完成并整理入库
    pub library_added: bool,
    /// 下载彻底失败（重试用尽、内核报错、坏种且暂无替代版本）
    pub download_failed: bool,
    /// 磁盘空间不足，任务无法开始
    pub disk_low: bool,
    /// 缺集提醒
    pub episode_missing: bool,
    /// 有新版本
    pub update_available: bool,
}

impl Default for NotificationEvents {
    fn default() -> Self {
        Self {
            library_added: true,
            download_failed: true,
            disk_low: true,
            episode_missing: true,
            update_available: true,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct SystemChannel {
    pub enabled: bool,
}

impl Default for SystemChannel {
    fn default() -> Self {
        Self { enabled: true }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct TelegramChannel {
    pub enabled: bool,
    /// 机器人令牌（凭据）
    pub bot_token: String,
    pub chat_id: String,
    /// 自建的 Bot API 反向代理地址，留空用官方 `https://api.telegram.org`
    pub api_url: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct BarkChannel {
    pub enabled: bool,
    pub server_url: String,
    /// 设备密钥（凭据）
    pub device_key: String,
}

impl Default for BarkChannel {
    fn default() -> Self {
        Self {
            enabled: false,
            server_url: "https://api.day.app".into(),
            device_key: String::new(),
        }
    }
}

impl Settings {
    /// 规范化（去除首尾空白）并校验，返回可安全持久化的设置。
    pub fn normalized(mut self) -> AppResult<Self> {
        let net = &mut self.network;
        net.proxy_url = net.proxy_url.trim().to_owned();
        net.bangumi_api_url = net.bangumi_api_url.trim().trim_end_matches('/').to_owned();
        net.bangumi_image_url = net.bangumi_image_url.trim().trim_end_matches('/').to_owned();
        let n = &mut self.notification;
        for v in [&mut n.telegram.bot_token, &mut n.telegram.chat_id, &mut n.bark.device_key] {
            *v = v.trim().to_owned();
        }
        for v in [&mut n.telegram.api_url, &mut n.bark.server_url] {
            *v = v.trim().trim_end_matches('/').to_owned();
        }
        let sub = &mut self.subscription;
        for site in &mut sub.sites {
            site.name = site.name.trim().to_owned();
            if site.name.is_empty() {
                site.name = site.id.clone();
            }
            site.url = site.url.trim().to_owned();
        }
        // 选中的资源站被删掉或停用后回到全部资源站
        if !sub.sites.iter().any(|s| s.id == sub.source && s.enabled) {
            sub.source = crate::providers::sites::ALL.to_owned();
        }
        self.validate()?;
        Ok(self)
    }

    pub fn validate(&self) -> AppResult<()> {
        if !matches!(self.general.probe_concurrency, 0 | 2 | 5 | 10) {
            return Err(AppError::validation("general.probeConcurrency", "测速并发数可选不限、2、5 或 10"));
        }
        validate_dir("storage.downloadDir", &self.storage.download_dir)?;
        validate_dir("storage.libraryDir", &self.storage.library_dir)?;
        let (dl, lib) = (comparable_path(&self.storage.download_dir), comparable_path(&self.storage.library_dir));
        let (dl, lib) = (&dl, &lib);
        if dl == lib {
            return Err(AppError::validation_t("storage.downloadDir", "dirsSame", &[], "下载目录与媒体库目录不能相同"));
        }
        if dl.starts_with(lib) || lib.starts_with(dl) {
            return Err(AppError::validation_t(
                "storage.downloadDir",
                "dirsNested",
                &[],
                "下载目录与媒体库目录不能互相包含",
            ));
        }

        let res = &self.subscription.resolution_fallback;
        if res.contains(&Resolution::Any) || res.iter().enumerate().any(|(i, r)| res[..i].contains(r)) {
            return Err(AppError::validation_t(
                "subscription.resolutionFallback",
                "resolutionFallback",
                &[],
                "清晰度降级顺序不能重复，也不能包含「不限」",
            ));
        }
        let sub = &self.subscription.subtitle_fallback;
        if sub.iter().enumerate().any(|(i, r)| sub[..i].contains(r)) {
            return Err(AppError::validation_t(
                "subscription.subtitleFallback",
                "subtitleFallback",
                &[],
                "字幕降级顺序不能重复",
            ));
        }
        if self.subscription.wait_minutes > SubscriptionSettings::MAX_WAIT_MINUTES {
            return Err(AppError::validation_t(
                "subscription.waitMinutes",
                "range",
                &[("min", "0".into()), ("max", "1440".into())],
                "等待时间需在 0 到 1440 分钟之间",
            ));
        }
        let window = self.subscription.switch_window_minutes;
        if !(SubscriptionSettings::MIN_SWITCH_WINDOW_MINUTES..=SubscriptionSettings::MAX_SWITCH_WINDOW_MINUTES).contains(&window) {
            return Err(AppError::validation_t(
                "subscription.switchWindowMinutes",
                "range",
                &[("min", "1".into()), ("max", "1440".into())],
                "监测周期需在 1 到 1440 分钟之间",
            ));
        }
        if !(1..=SubscriptionSettings::MAX_SWITCH_MIN_PROGRESS).contains(&self.subscription.switch_min_progress) {
            return Err(AppError::validation_t(
                "subscription.switchMinProgress",
                "range",
                &[("min", "1".into()), ("max", "100".into())],
                "最低进度增量需在 1 到 100 之间",
            ));
        }

        if self.subscription.exclude_words.chars().count() > 2000 {
            return Err(AppError::validation("subscription.excludeWords", "全局排除词最多 2000 个字符"));
        }
        crate::subscription::rules::parse_words(&self.subscription.exclude_words)
            .map_err(|e| AppError::validation("subscription.excludeWords", format!("正则无效 {e}")))?;

        let r = &self.subscription.refresh_interval_minutes;
        if !(SubscriptionSettings::MIN_REFRESH_MINUTES..=SubscriptionSettings::MAX_REFRESH_MINUTES).contains(r) {
            return Err(AppError::validation_t(
                "subscription.refreshIntervalMinutes",
                "range",
                &[
                    ("min", SubscriptionSettings::MIN_REFRESH_MINUTES.to_string()),
                    ("max", SubscriptionSettings::MAX_REFRESH_MINUTES.to_string()),
                ],
                format!(
                    "刷新间隔需在 {} 到 {} 分钟之间",
                    SubscriptionSettings::MIN_REFRESH_MINUTES,
                    SubscriptionSettings::MAX_REFRESH_MINUTES
                ),
            ));
        }

        if !(1..=20).contains(&self.download.max_active_downloads) {
            return Err(AppError::validation_t(
                "download.maxActiveDownloads",
                "range",
                &[("min", "1".into()), ("max", "20".into())],
                "同时下载数需在 1 到 20 之间",
            ));
        }
        let ratio = self.download.seed_ratio_limit;
        if !ratio.is_finite() || !(0.0..=DownloadSettings::MAX_SEED_RATIO).contains(&ratio) {
            return Err(AppError::validation("download.seedRatioLimit", "分享率上限需在 0 到 100 之间"));
        }
        let port = self.download.listen_port;
        if port != 0 && port < 1024 {
            return Err(AppError::validation("download.listenPort", "监听端口需在 1024 到 65535 之间，0 表示随机"));
        }

        for (i, site) in self.subscription.sites.iter().enumerate() {
            use crate::providers::sites::{KEYWORD, SiteKind};
            let ok = site.host().is_some()
                && matches!(site.url.split_once("://").map(|(s, _)| s), Some("http" | "https"))
                && (site.kind == SiteKind::BangumiPage) != site.url.contains(KEYWORD);
            if !ok {
                return Err(AppError::validation_t(
                    "subscription.sites",
                    "siteInvalid",
                    &[("name", site.name.clone())],
                    format!("资源站「{}」的地址无效", site.name),
                ));
            }
            if self.subscription.sites[..i].iter().any(|s| s.id == site.id) {
                return Err(AppError::validation_t(
                    "subscription.sites",
                    "siteDuplicate",
                    &[("name", site.name.clone())],
                    format!("资源站「{}」重复添加", site.name),
                ));
            }
        }

        if !self.network.proxy_url.is_empty() {
            let parsed = url::Url::parse(&self.network.proxy_url)
                .map_err(|_| AppError::validation_t("network.proxyUrl", "proxyFormat", &[], "代理地址格式无效，例如 http://127.0.0.1:7890"))?;
            if !matches!(parsed.scheme(), "http" | "https" | "socks5" | "socks5h") || parsed.host_str().is_none() {
                return Err(AppError::validation_t(
                    "network.proxyUrl",
                    "proxyScheme",
                    &[],
                    "仅支持 http、https、socks5 代理",
                ));
            }
        }
        // 通知渠道：允许先打开开关再填写，只校验已填写的地址格式（掩码表示凭据不变，跳过）
        let n = &self.notification;
        for (field, url) in [
            ("notification.telegram", n.telegram.api_url.as_str()),
            ("notification.bark", n.bark.server_url.as_str()),
        ] {
            if !url.is_empty() && url != super::secret::MASK && !is_http_url(url) {
                return Err(AppError::validation(field, "地址格式无效，需以 http:// 或 https:// 开头"));
            }
        }
        // 选了自定义但还没填接口地址时视同关闭，不报错，方便先选再填
        if !self.network.bangumi_api_url.is_empty() {
            validate_web_url("network.bangumiApiUrl", &self.network.bangumi_api_url)?;
        }
        if !self.network.bangumi_image_url.is_empty() {
            validate_web_url("network.bangumiImageUrl", &self.network.bangumi_image_url)?;
            // 封面在界面里直接加载，页面安全策略只允许 https 图片
            if !self.network.bangumi_image_url.starts_with("https://") {
                return Err(AppError::validation_t("network.bangumiImageUrl", "imageHttps", &[], "图片地址需使用 https"));
            }
        }
        Ok(())
    }
}

fn is_http_url(value: &str) -> bool {
    url::Url::parse(value).is_ok_and(|u| matches!(u.scheme(), "http" | "https") && u.host_str().is_some())
}

/// 备用源地址：http(s)，不带查询参数
fn validate_web_url(field: &str, value: &str) -> AppResult<()> {
    let ok =
        url::Url::parse(value).is_ok_and(|u| matches!(u.scheme(), "http" | "https") && u.host_str().is_some() && u.query().is_none() && u.fragment().is_none());
    if ok {
        Ok(())
    } else {
        Err(AppError::validation_t(field, "urlFormat", &[], "地址格式无效，例如 https://api.example.com"))
    }
}

fn validate_dir(field: &str, path: &Path) -> AppResult<()> {
    if path.as_os_str().is_empty() {
        return Err(AppError::validation_t(field, "dirEmpty", &[], "请选择目录"));
    }
    if !path.is_absolute() {
        return Err(AppError::validation_t(field, "dirRelative", &[], "请使用完整路径"));
    }
    if path.components().any(|c| matches!(c, std::path::Component::ParentDir)) {
        return Err(AppError::validation_t(field, "dirParent", &[], "路径不能包含 \"..\""));
    }
    Ok(())
}

/// 用于比较目录的路径：Windows 文件系统不区分大小写，且忽略分隔符差异
fn comparable_path(p: &Path) -> PathBuf {
    if cfg!(windows) {
        PathBuf::from(p.to_string_lossy().replace('/', "\\").to_lowercase())
    } else {
        p.to_path_buf()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validates_seed_and_port_settings() {
        let mut s = Settings::default();
        assert_eq!(s.download.listen_port, 6881);
        s.download.seed_ratio_limit = 101.0;
        assert!(s.validate().is_err());
        s.download.seed_ratio_limit = f64::NAN;
        assert!(s.validate().is_err());
        s.download.seed_ratio_limit = 1.5;
        assert!(s.validate().is_ok());
        s.download.listen_port = 80;
        assert!(s.validate().is_err());
        s.download.listen_port = 0;
        assert!(s.validate().is_ok());
    }

    #[test]
    fn disabled_sites_are_skipped() {
        let site = |id: &str, enabled: bool| -> crate::providers::sites::Site {
            serde_json::from_value(serde_json::json!({"id": id, "name": id, "url": format!("https://{id}/rss?k={{keyword}}"), "enabled": enabled}))
                .expect("site")
        };
        // 旧配置没有 enabled 字段，按启用读取
        let old: crate::providers::sites::Site = serde_json::from_str(r#"{"id":"a","name":"a","url":"https://a/{keyword}"}"#).expect("parse");
        assert!(old.enabled);
        let mut sub = SubscriptionSettings {
            sites: vec![site("a", true), site("b", false)],
            ..Default::default()
        };
        let ids = |sub: &SubscriptionSettings| sub.selected_sites().iter().map(|s| s.id.clone()).collect::<Vec<_>>();
        assert_eq!(ids(&sub), ["a"]);
        sub.source = "b".into();
        assert_eq!(ids(&sub), ["a"], "单选的站停用后回到全部启用的站");
        sub.sites[0].enabled = false;
        assert!(ids(&sub).is_empty());
    }

    #[test]
    fn defaults_are_valid() {
        Settings::default().validate().expect("defaults must validate");
    }

    #[test]
    fn missing_fields_fall_back_to_defaults() {
        let s: Settings = serde_json::from_str(r#"{"general":{"theme":"light"}}"#).expect("parse");
        assert_eq!(s.general.theme, Theme::Light);
        assert!(s.general.minimize_to_tray);
        assert!(s.general.auto_probe);
        assert!(s.general.prefetch_next);
        assert_eq!(s.general.probe_concurrency, 0);
        assert_eq!(s.subscription.refresh_interval_minutes, 30);
        assert_eq!(s.subscription.selection_mode, SelectionMode::Auto);
        let s: Settings = serde_json::from_str(r#"{"subscription":{"selectionMode":"pinnedGroup"}}"#).expect("parse");
        assert_eq!(s.subscription.selection_mode, SelectionMode::PinnedGroup);
    }

    #[test]
    fn fallback_orders_parse_and_validate() {
        let s: Settings =
            serde_json::from_str(r#"{"subscription":{"resolutionFallback":["720p","2160p"],"subtitleFallback":["zh-Hant","unknown"]}}"#).expect("parse");
        assert_eq!(s.subscription.resolution_fallback, vec![Resolution::P720, Resolution::P2160]);
        assert_eq!(s.subscription.subtitle_fallback, vec![SubtitleFallback::ZhHant, SubtitleFallback::Unknown]);
        s.validate().expect("valid");
        let mut bad = s.clone();
        bad.subscription.resolution_fallback = vec![Resolution::P720, Resolution::P720];
        assert!(matches!(bad.validate(), Err(AppError::Validation { ref field, .. }) if field == "subscription.resolutionFallback"));
        bad.subscription.resolution_fallback = vec![Resolution::Any];
        assert!(bad.validate().is_err());
        let mut bad = s;
        bad.subscription.subtitle_fallback = vec![SubtitleFallback::Unknown, SubtitleFallback::Unknown];
        assert!(matches!(bad.validate(), Err(AppError::Validation { ref field, .. }) if field == "subscription.subtitleFallback"));
    }

    #[test]
    fn mirror_presets_and_custom_urls() {
        let mut n = NetworkSettings::default();
        assert_eq!(n.mirror_hosts(), None);
        n.bangumi_mirror = BangumiMirror::Anibt;
        assert_eq!(n.mirror_hosts().unwrap().api, "https://bgmapi.anibt.net");
        n.bangumi_mirror = BangumiMirror::Custom;
        assert_eq!(n.mirror_hosts(), None, "自定义但未填地址视同关闭");
        n.bangumi_api_url = "https://bgm.example.com/api/".into();
        let m = n.mirror_hosts().unwrap();
        assert_eq!((m.api.as_str(), m.image), ("https://bgm.example.com/api", None));

        let mut s = Settings::default();
        s.network.bangumi_api_url = "ftp://x".into();
        assert!(matches!(s.validate(), Err(AppError::Validation { ref field, .. }) if field == "network.bangumiApiUrl"));
        s.network.bangumi_api_url = String::new();
        s.network.bangumi_image_url = "https://img.example.com/?a=1".into();
        assert!(matches!(s.validate(), Err(AppError::Validation { ref field, .. }) if field == "network.bangumiImageUrl"));
        s.network.bangumi_image_url = "http://img.example.com".into();
        assert!(matches!(s.validate(), Err(AppError::Validation { ref field, .. }) if field == "network.bangumiImageUrl"));
        s.network.bangumi_image_url = "https://img.example.com".into();
        assert!(s.validate().is_ok());
        assert_eq!(serde_json::to_value(BangumiMirror::BgmLat).unwrap(), "bgmLat");
    }

    #[test]
    fn rejects_bad_proxy() {
        let mut s = Settings::default();
        s.network.proxy_url = "ftp://x".into();
        assert!(matches!(s.validate(), Err(AppError::Validation { ref field, .. }) if field == "network.proxyUrl"));
        s.network.proxy_url = "  socks5://127.0.0.1:1080 ".into();
        assert!(s.normalized().is_ok());
    }

    #[test]
    fn rejects_relative_or_traversal_dirs() {
        let mut s = Settings::default();
        s.storage.library_dir = PathBuf::from("anime");
        assert!(s.validate().is_err());
        let mut s = Settings::default();
        s.storage.download_dir = s.storage.download_dir.join("..").join("x");
        assert!(s.validate().is_err());
    }

    #[test]
    fn rejects_same_or_nested_dirs() {
        let mut s = Settings::default();
        s.storage.download_dir = s.storage.library_dir.clone();
        assert!(s.validate().is_err());
        let mut s = Settings::default();
        s.storage.download_dir = s.storage.library_dir.join("dl");
        assert!(s.validate().is_err());
    }

    #[test]
    fn rejects_out_of_range_numbers() {
        let mut s = Settings::default();
        s.subscription.refresh_interval_minutes = 1;
        assert!(s.validate().is_err());
        let mut s = Settings::default();
        s.download.max_active_downloads = 0;
        assert!(s.validate().is_err());
    }

    #[test]
    fn notification_defaults_and_validation() {
        let s = Settings::default();
        assert!(s.notification.events.library_added && s.notification.system.enabled);
        assert!(!s.notification.telegram.enabled);
        let json = serde_json::to_value(&s).expect("serialize");
        assert_eq!(json["notification"]["bark"]["deviceKey"], "");
        assert_eq!(json["notification"]["events"]["diskLow"], true);
        let mut bad = Settings::default();
        bad.notification.bark.server_url = "ftp://x".into();
        assert!(matches!(bad.validate(), Err(AppError::Validation { ref field, .. }) if field == "notification.bark"));
        bad.notification.bark.server_url = "https://bark.example.com/".into();
        bad.notification.telegram.bot_token = "  123:abc  ".into();
        let ok = bad.normalized().expect("valid");
        assert_eq!(ok.notification.telegram.bot_token, "123:abc");
        assert_eq!(ok.notification.bark.server_url, "https://bark.example.com");
    }

    #[test]
    fn serializes_camel_case() {
        let json = serde_json::to_value(Settings::default()).expect("serialize");
        assert_eq!(json["general"]["minimizeToTray"], true);
        assert_eq!(json["subscription"]["preferredResolution"], "1080p");
        assert_eq!(json["general"]["language"], "zh-CN");
        assert_eq!(json["subscription"]["selectionMode"], "auto");
    }
}
