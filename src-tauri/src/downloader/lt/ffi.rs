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
    }

    struct LtFile {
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

    unsafe extern "C++" {
        include!("aninest/native/lt/bridge.h");

        type Session;

        fn lt_version() -> String;
        fn new_session(settings: &LtSettings) -> Result<UniquePtr<Session>>;

        fn apply_settings(self: &Session, settings: &LtSettings) -> Result<()>;
        /// 返回 info hash；同一种子已存在时直接返回其 hash
        fn add_torrent_file(self: &Session, data: &[u8], save_path: &str) -> Result<String>;
        fn add_magnet(self: &Session, uri: &str, save_path: &str) -> Result<String>;
        /// 从断点数据恢复任务（同步添加，返回后即可在任务列表中查到）
        fn add_resume_data(self: &Session, data: &[u8]) -> Result<String>;
        fn torrents(self: &Session) -> Result<Vec<LtTorrent>>;
        fn files(self: &Session, hash: &str) -> Result<Vec<LtFile>>;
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
        /// 主动连接指定 peer（测试中用于本机互连）
        #[allow(dead_code)]
        fn connect_peer(self: &Session, hash: &str, ip: &str, port: u16) -> Result<()>;
    }
}

// SAFETY: Session 的所有方法在 C++ 侧要么只调用线程安全的 lt::session 接口，要么持有内部互斥锁。
unsafe impl Send for bridge::Session {}
unsafe impl Sync for bridge::Session {}
