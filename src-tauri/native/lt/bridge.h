// AniNest 内嵌 libtorrent 的最小 C++ 封装，供 cxx 桥接调用（声明见 src/downloader/lt/ffi.rs）。
// 文件读写由 Rust 侧负责，这里只与 lt::session 交互，避免各平台路径编码问题。
#pragma once

#include <atomic>
#include <cstdint>
#include <memory>
#include <map>
#include <mutex>
#include <string>

#include "rust/cxx.h"

namespace libtorrent {
struct session;
struct torrent_handle;
}

namespace aninest_lt {

rust::String source_hash(rust::Slice<const std::uint8_t> data, rust::Str magnet);

struct LtSettings;
struct LtTorrent;
struct LtProbe;
struct LtFile;
struct LtEvent;
struct LtNetStatus;
struct LtStreamInfo;

class Session {
public:
  explicit Session(LtSettings const& settings);
  ~Session();

  void apply_settings(LtSettings const& settings) const;
  rust::String add_torrent_file(rust::Slice<const std::uint8_t> data, rust::Str save_path) const;
  rust::String add_magnet(rust::Str uri, rust::Str save_path) const;
  rust::String add_resume_data(rust::Slice<const std::uint8_t> data, bool paused) const;
  // Library candidates run on the final session, without occupying download slots.
  void probe_begin(rust::Slice<const std::uint8_t> data, rust::Str magnet, rust::Str path) const;
  rust::Vec<LtFile> probe_files(rust::Str path) const;
  void probe_plan(rust::Str path, rust::Slice<const std::int32_t> skip) const;
  LtProbe probe_status(rust::Str path) const;
  rust::String probe_end(rust::Str path, bool promote, bool discard) const;
  void probe_hold(rust::Str path, bool blocked) const;
  rust::Vec<LtTorrent> torrents() const;
  rust::Vec<LtFile> files(rust::Str hash) const;
  void set_file_priorities(rust::Str hash, rust::Slice<const std::int32_t> indices, rust::Slice<const std::uint8_t> priorities) const;
  void pause(rust::Str hash) const;
  void resume(rust::Str hash) const;
  void set_extra(rust::Str hash, bool extra) const;
  void remove(rust::Str hash, bool delete_files) const;
  rust::Vec<LtEvent> pump(std::int32_t wait_ms) const;
  void save_resume(bool all) const;
  std::int32_t outstanding() const;
  void pause_session() const;
  std::uint16_t listen_port() const;
  void post_stats() const;
  LtNetStatus net_status() const;
  void connect_peer(rust::Str hash, rust::Str ip, std::uint16_t port) const;

  // 在线播放（独立会话）：加入后只取元数据，文件默认不下载，由应用层按租约选择文件与分片
  rust::String stream_add(rust::Slice<const std::uint8_t> data, rust::Str magnet, rust::Str save_path) const;
  LtStreamInfo stream_info(rust::Str hash) const;
  rust::Vec<std::uint8_t> stream_have(rust::Str hash, std::int32_t first, std::int32_t last) const;
  void stream_upload_only(rust::Str hash, bool enabled) const;
  void stream_files(rust::Str hash, rust::Slice<const std::int32_t> wanted) const;
  void stream_deadlines(rust::Str hash, rust::Slice<const std::int32_t> pieces, rust::Slice<const std::int32_t> deadlines) const;

private:
  libtorrent::torrent_handle find(rust::Str hash) const;
  bool exists(std::string const& hash) const;
  void request_save(libtorrent::torrent_handle const& h) const;

  bool speculative(libtorrent::torrent_handle const& h) const;
  mutable std::mutex probe_mutex_;
  mutable std::map<std::string, std::shared_ptr<libtorrent::torrent_handle>> probes_;
  std::unique_ptr<libtorrent::session> ses_;
  mutable std::atomic<int> outstanding_{0};
  // pop_alerts 返回的指针在下次调用前有效，串行化处理
  mutable std::mutex alert_mutex_;
  int incoming_metric_ = -1;
  // 端口状态：监听失败原因、UPnP/NAT-PMP 映射到的外部端口、是否收到过外部主动连接
  mutable std::atomic<bool> has_incoming_{false};
  mutable std::atomic<int> mapped_port_{0};
  mutable std::atomic<int> local_port_{0};
  mutable std::mutex net_mutex_;
  mutable std::string listen_error_;
  mutable std::string mapping_error_;
  // 每个任务最近一次 tracker 汇报失败的原因（汇报成功后由 current_tracker 判断，不再显示）
  mutable std::map<std::string, std::string> tracker_errors_;
};

rust::String lt_version();
std::unique_ptr<Session> new_session(LtSettings const& settings);

} // namespace aninest_lt
