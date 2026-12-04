// AniNest 内嵌 libtorrent 的最小 C++ 封装，供 cxx 桥接调用（声明见 src/downloader/lt/ffi.rs）。
// 文件读写由 Rust 侧负责，这里只与 lt::session 交互，避免各平台路径编码问题。
#pragma once

#include <atomic>
#include <cstdint>
#include <memory>
#include <mutex>

#include "rust/cxx.h"

namespace libtorrent {
struct session;
struct torrent_handle;
}

namespace aninest_lt {

struct LtSettings;
struct LtTorrent;
struct LtFile;
struct LtEvent;

class Session {
public:
  explicit Session(LtSettings const& settings);
  ~Session();

  void apply_settings(LtSettings const& settings) const;
  rust::String add_torrent_file(rust::Slice<const std::uint8_t> data, rust::Str save_path) const;
  rust::String add_magnet(rust::Str uri, rust::Str save_path) const;
  rust::String add_resume_data(rust::Slice<const std::uint8_t> data) const;
  rust::Vec<LtTorrent> torrents() const;
  rust::Vec<LtFile> files(rust::Str hash) const;
  void pause(rust::Str hash) const;
  void resume(rust::Str hash) const;
  void set_extra(rust::Str hash, bool extra) const;
  void remove(rust::Str hash, bool delete_files) const;
  rust::Vec<LtEvent> pump(std::int32_t wait_ms) const;
  void save_resume(bool all) const;
  std::int32_t outstanding() const;
  void pause_session() const;
  std::uint16_t listen_port() const;
  void connect_peer(rust::Str hash, rust::Str ip, std::uint16_t port) const;

private:
  libtorrent::torrent_handle find(rust::Str hash) const;
  bool exists(std::string const& hash) const;
  void request_save(libtorrent::torrent_handle const& h) const;

  std::unique_ptr<libtorrent::session> ses_;
  mutable std::atomic<int> outstanding_{0};
  // pop_alerts 返回的指针在下次调用前有效，串行化处理
  mutable std::mutex alert_mutex_;
};

rust::String lt_version();
std::unique_ptr<Session> new_session(LtSettings const& settings);

} // namespace aninest_lt
