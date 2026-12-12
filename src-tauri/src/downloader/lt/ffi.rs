//! libtorrent 的 cxx 桥接声明。C++ 实现见 native/lt/bridge.cpp。
//! C++ 侧抛出的异常由 cxx 转成 `Err(cxx::Exception)`，不会跨 FFI 传播。

#[cxx::bridge(namespace = "aninest_lt")]
pub mod bridge {
    /// 会话设置。速率单位为字节/秒，0 表示不限。
    struct LtSettings {
        download_rate: i32,
        upload_rate: i32,
        active_downloads: i32,
        active_seeds: i32,
        active_limit: i32,
        /// 0 直连，2 socks5，3 socks5 带认证，4 http，5 http 带认证（与 settings_pack::proxy_type_t 一致）
        proxy_type: u8,
        proxy_host: String,
        proxy_port: u16,
        proxy_username: String,
        proxy_password: String,
        /// 是否让 peer 连接也走代理（仅 socks5 可靠）
        proxy_peers: bool,
        /// BT 监听端口（TCP 与 uTP 共用），0 表示随机
        listen_port: u16,
        /// UPnP / NAT-PMP 端口映射（在线播放的独立会话关闭，固定端口留给资源库内核）
        port_mapping: bool,
    }

    struct LtProbe {
        hash: String,
        verified: i64,
        total: i64,
        finished: bool,
        failed: bool,
    }

    struct LtTorrent {
        hash: String,
        /// 种子同时有 v2 hash 时的 v2 值（小写十六进制），否则为空。
        /// 仅有 v2 的磁力取得元数据后，`hash` 会从 v2 变为 v1，用它找回原来的标签
        hash_v2: String,
        /// 所选文件的分片全部通过校验（进度 100% 时可能还有分片在写入或校验）
        finished: bool,
        name: String,
        /// 0 校验中，1 下载中（含获取元数据），2 已完成所选文件，3 做种中
        state: u8,
        paused: bool,
        /// 在自动管理队列中等待（未真正开始传输）
        queued: bool,
        /// 受自动队列管理（计入同时下载数）
        auto_managed: bool,
        has_metadata: bool,
        progress: f64,
        total_wanted: i64,
        total_wanted_done: i64,
        download_rate: i64,
        upload_rate: i64,
        save_path: String,
        /// 空字符串表示无错误
        error: String,
        /// 已连接的做种者 / 全部 peer 数
        num_seeds: i32,
        num_peers: i32,
        /// tracker 汇报的整个种子群做种者 / 下载者数，未知时为 -1 或 0
        list_seeds: i32,
        list_peers: i32,
        /// 累计上传 / 下载字节（随断点数据保存，重启不清零）
        all_time_upload: i64,
        all_time_download: i64,
        /// 累计做种时长（秒）
        seeding_secs: i64,
        /// 当前正常工作的 tracker，空表示没有
        tracker: String,
        /// 最近一次 tracker 汇报失败的原因
        tracker_error: String,
    }

    struct LtFile {
        /// 内核中的文件序号（含填充文件），设置优先级时使用
        index: i32,
        /// 0 不下载，1–7 下载（4 为默认）
        priority: u8,
        /// 相对保存目录的路径
        path: String,
        size: i64,
        /// 已完成的字节数（按分块计）
        done: i64,
    }

    /// pump 返回的内核事件
    struct LtEvent {
        /// 0 错误消息，1 断点数据可写盘，2 任务已移除（应删除其断点文件）
        kind: u8,
        hash: String,
        data: Vec<u8>,
        message: String,
    }

    struct LtStreamFile {
        index: i32,
        /// 相对保存目录的路径
        path: String,
        size: i64,
        /// 在整个种子数据中的偏移（含填充文件）
        offset: i64,
        /// 填充文件（v2 / 混合种子的对齐填充，不是实际内容）
        pad: bool,
        /// 当前优先级（0 不下载）
        priority: u8,
    }

    /// 在线播放种子的元数据与运行状态
    struct LtStreamInfo {
        has_metadata: bool,
        has_web_seeds: bool,
        name: String,
        piece_length: i32,
        num_pieces: i32,
        /// 最后一个分片的长度
        last_piece_size: i32,
        files: Vec<LtStreamFile>,
        payload: i64,
        download_rate: i64,
        upload_rate: i64,
        num_peers: i32,
        num_seeds: i32,
        /// 空字符串表示无错误
        error: String,
        save_path: String,
    }

    /// 端口与连通性
    struct LtNetStatus {
        listen_port: u16,
        /// 监听失败的原因，空表示正常
        listen_error: String,
        /// UPnP / NAT-PMP 映射成功的外部端口，0 表示没有
        mapped_port: u16,
        mapping_error: String,
        /// 收到过外部 peer 的主动连接：端口可从外网访问
        has_incoming: bool,
    }

    unsafe extern "C++" {
        include!("aninest/native/lt/bridge.h");

        type Session;

        fn lt_version() -> String;
        fn new_session(settings: &LtSettings) -> Result<UniquePtr<Session>>;

        fn apply_settings(self: &Session, settings: &LtSettings) -> Result<()>;
        /// 返回 info hash；同一种子已存在时直接返回其 hash
        fn add_torrent_file(self: &Session, data: &[u8], save_path: &str) -> Result<String>;
        fn add_magnet(self: &Session, uri: &str, save_path: &str) -> Result<String>;
        /// 从断点数据恢复任务（同步添加，返回后即可在任务列表中查到）；paused 为 true 时以暂停、非自动管理状态登记
        fn add_resume_data(self: &Session, data: &[u8], paused: bool) -> Result<String>;
        fn probe_begin(self: &Session, data: &[u8], magnet: &str, path: &str) -> Result<()>;
        fn probe_files(self: &Session, path: &str) -> Result<Vec<LtFile>>;
        fn probe_plan(self: &Session, path: &str, skip: &[i32]) -> Result<()>;
        fn probe_status(self: &Session, path: &str) -> Result<LtProbe>;
        fn probe_hold(self: &Session, path: &str, blocked: bool) -> Result<()>;
        fn probe_end(self: &Session, path: &str, promote: bool, discard: bool) -> Result<String>;
        fn torrents(self: &Session) -> Result<Vec<LtTorrent>>;
        fn files(self: &Session, hash: &str) -> Result<Vec<LtFile>>;
        /// 设置文件优先级：`indices[i]` 号文件设为 `priorities[i]`，其余不变
        fn set_file_priorities(self: &Session, hash: &str, indices: &[i32], priorities: &[u8]) -> Result<()>;
        fn pause(self: &Session, hash: &str) -> Result<()>;
        fn resume(self: &Session, hash: &str) -> Result<()>;
        /// extra=true：移出自动队列直接下载，不占用同时下载数；false：回到自动队列（排在最前）
        fn set_extra(self: &Session, hash: &str, extra: bool) -> Result<()>;
        fn remove(self: &Session, hash: &str, delete_files: bool) -> Result<()>;
        /// 等待最多 wait_ms 毫秒并取出内核事件
        fn pump(self: &Session, wait_ms: i32) -> Result<Vec<LtEvent>>;
        /// 请求保存断点数据：all=false 只保存有变化的任务。结果经 pump 返回。
        fn save_resume(self: &Session, all: bool) -> Result<()>;
        /// 尚未返回的断点保存请求数
        fn outstanding(self: &Session) -> Result<i32>;
        /// 暂停整个会话（退出前调用）
        fn pause_session(self: &Session) -> Result<()>;
        /// 当前监听端口
        fn listen_port(self: &Session) -> Result<u16>;
        /// 请求会话统计（结果经 pump 更新端口连通状态）
        fn post_stats(self: &Session) -> Result<()>;
        fn net_status(self: &Session) -> Result<LtNetStatus>;
        /// 在线播放：加入种子（data 非空为 .torrent 内容，否则用磁力），只取元数据、不下载任何文件
        fn source_hash(data: &[u8], magnet: &str) -> Result<String>;
        fn stream_add(self: &Session, data: &[u8], magnet: &str, save_path: &str) -> Result<String>;
        fn stream_info(self: &Session, hash: &str) -> Result<LtStreamInfo>;
        /// [first, last] 分片是否已下载并通过校验（1 是 0 否）
        fn stream_have(self: &Session, hash: &str, first: i32, last: i32) -> Result<Vec<u8>>;
        fn stream_upload_only(self: &Session, hash: &str, enabled: bool) -> Result<()>;
        /// 只下载这些文件，其余文件优先级设为 0
        fn stream_files(self: &Session, hash: &str, wanted: &[i32]) -> Result<()>;
        /// 清除旧的紧急分片后，为这些分片设置截止时间（毫秒）
        fn stream_deadlines(self: &Session, hash: &str, pieces: &[i32], deadlines: &[i32]) -> Result<()>;
        /// 主动连接指定 peer（测试中用于本机互连）
        #[allow(dead_code)]
        fn connect_peer(self: &Session, hash: &str, ip: &str, port: u16) -> Result<()>;
    }
}

// SAFETY: Session 的所有方法在 C++ 侧要么只调用线程安全的 lt::session 接口，要么持有内部互斥锁。
unsafe impl Send for bridge::Session {}
unsafe impl Sync for bridge::Session {}
