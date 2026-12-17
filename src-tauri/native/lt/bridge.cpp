// AniNest 内嵌 libtorrent 封装实现。所有异常向上抛出，由 cxx 转为 Rust 的 Err。

#include "aninest/native/lt/bridge.h"
#include "aninest/src/downloader/lt/ffi.rs.h"

#include <chrono>
#include <stdexcept>
#include <string>
#include <vector>

#include <libtorrent/add_torrent_params.hpp>
#include <libtorrent/address.hpp>
#include <libtorrent/socket.hpp>
#include <libtorrent/alert_types.hpp>
#include <libtorrent/magnet_uri.hpp>
#include <libtorrent/posix_disk_io.hpp>
#include <libtorrent/read_resume_data.hpp>
#include <libtorrent/session.hpp>
#include <libtorrent/session_params.hpp>
#include <libtorrent/session_stats.hpp>
#include <libtorrent/download_priority.hpp>
#include <libtorrent/settings_pack.hpp>
#include <libtorrent/torrent_handle.hpp>
#include <libtorrent/torrent_info.hpp>
#include <libtorrent/torrent_status.hpp>
#include <libtorrent/version.hpp>
#include <libtorrent/write_resume_data.hpp>

namespace aninest_lt {

namespace {

template <typename Hash>
std::string to_hex(Hash const& h) {
  static char const digits[] = "0123456789abcdef";
  std::string out;
  out.reserve(h.size() * 2);
  for (auto c : h) {
    auto b = static_cast<unsigned char>(c);
    out.push_back(digits[b >> 4]);
    out.push_back(digits[b & 0xf]);
  }
  return out;
}

// 优先使用 v1 hash（与 RSS 中的 BTIH 一致），纯 v2 种子使用 v2 hash
std::string hash_str(lt::info_hash_t const& ih) {
  return ih.has_v1() ? to_hex(ih.v1) : to_hex(ih.v2);
}

rust::String lossy(std::string const& s) { return rust::String::lossy(s); }

lt::span<char const> as_span(rust::Slice<const std::uint8_t> data) {
  return {reinterpret_cast<char const*>(data.data()), static_cast<std::ptrdiff_t>(data.size())};
}

void apply_user_settings(lt::settings_pack& p, LtSettings const& s) {
  p.set_int(lt::settings_pack::download_rate_limit, s.download_rate);
  p.set_int(lt::settings_pack::upload_rate_limit, s.upload_rate);
  p.set_int(lt::settings_pack::active_downloads, s.active_downloads);
  p.set_int(lt::settings_pack::active_seeds, s.active_seeds);
  p.set_int(lt::settings_pack::active_limit, s.active_limit);
  // 同一端口监听 TCP 与 uTP（UDP），IPv4 与 IPv6；内核只在值变化时重新打开端口
  std::string const port = std::to_string(s.listen_port);
  p.set_str(lt::settings_pack::listen_interfaces, "0.0.0.0:" + port + ",[::]:" + port);

  p.set_int(lt::settings_pack::proxy_type, s.proxy_type);
  p.set_str(lt::settings_pack::proxy_hostname, std::string(s.proxy_host));
  p.set_int(lt::settings_pack::proxy_port, s.proxy_port);
  p.set_str(lt::settings_pack::proxy_username, std::string(s.proxy_username));
  p.set_str(lt::settings_pack::proxy_password, std::string(s.proxy_password));
  p.set_bool(lt::settings_pack::proxy_peer_connections, s.proxy_peers);
  p.set_bool(lt::settings_pack::proxy_tracker_connections, true);
  p.set_bool(lt::settings_pack::proxy_hostnames, true);
}

// 参考 qBittorrent 的默认值：多 tracker 层级同时汇报、较高连接数上限。
// 慢速任务也占队列名额：否则慢种子不受同时下载数限制、全部同时开始，设置形同虚设；
// 长期停滞的任务由应用层让出名额（等待资源）与停滞换源处理；它们与换源追加的来源一样移出自动队列（set_extra），不占名额
lt::settings_pack base_settings(LtSettings const& s) {
  lt::settings_pack p;
  p.set_str(lt::settings_pack::user_agent, std::string("AniNest libtorrent/") + LIBTORRENT_VERSION);
  p.set_int(lt::settings_pack::alert_mask,
            lt::alert_category::error | lt::alert_category::status | lt::alert_category::storage |
                lt::alert_category::port_mapping);
  p.set_bool(lt::settings_pack::announce_to_all_tiers, true);
#ifdef __ANDROID__
  p.set_int(lt::settings_pack::connections_limit, 100);
#else
  p.set_int(lt::settings_pack::connections_limit, 500);
#endif
  p.set_bool(lt::settings_pack::dont_count_slow_torrents, false);
  p.set_int(lt::settings_pack::stop_tracker_timeout, 3);
  p.set_bool(lt::settings_pack::enable_dht, true);
  p.set_bool(lt::settings_pack::enable_lsd, true);
  p.set_bool(lt::settings_pack::enable_upnp, s.port_mapping);
  p.set_bool(lt::settings_pack::enable_natpmp, s.port_mapping);
  apply_user_settings(p, s);
  return p;
}

} // namespace

Session::Session(LtSettings const& settings) {
  lt::session_params params(base_settings(settings));
#ifdef _WIN32
  // Windows 上内存映射文件会占用大量虚拟内存并拖慢系统缓存，改用常规文件读写（与 qBittorrent 默认一致）
  params.disk_io_constructor = lt::posix_disk_io_constructor;
#endif
  ses_ = std::make_unique<lt::session>(std::move(params));
  incoming_metric_ = lt::find_metric_idx("net.has_incoming_connections");
}

Session::~Session() = default;

void Session::apply_settings(LtSettings const& settings) const {
  lt::settings_pack p;
  apply_user_settings(p, settings);
  ses_->apply_settings(std::move(p));
}

bool Session::exists(std::string const& hash) const {
  for (auto const& h : ses_->get_torrents()) {
    if (h.is_valid() && hash_str(h.info_hashes()) == hash) {
      if (speculative(h)) throw std::runtime_error("该种子正在资源库测速");
      return true;
    }
  }
  return false;
}

lt::torrent_handle Session::find(rust::Str hash) const {
  std::string const want(hash);
  for (auto const& h : ses_->get_torrents()) {
    if (h.is_valid() && hash_str(h.info_hashes()) == want && !speculative(h)) return h;
  }
  throw std::runtime_error("下载内核中找不到该任务：" + want);
}

void Session::request_save(lt::torrent_handle const& h) const {
  if (!h.is_valid() || speculative(h)) return;
  outstanding_.fetch_add(1);
  h.save_resume_data(lt::torrent_handle::save_info_dict);
}

rust::String Session::add_torrent_file(rust::Slice<const std::uint8_t> data, rust::Str save_path) const {
  lt::error_code ec;
  auto ti = std::make_shared<lt::torrent_info>(as_span(data), ec, lt::from_span);
  if (ec) throw std::runtime_error("种子文件无效：" + ec.message());
  std::string hash = hash_str(ti->info_hashes());
  if (exists(hash)) return lossy(hash);

  lt::add_torrent_params p;
  p.ti = std::move(ti);
  p.save_path = std::string(save_path);
  request_save(ses_->add_torrent(std::move(p)));
  return lossy(hash);
}

rust::String Session::add_magnet(rust::Str uri, rust::Str save_path) const {
  lt::error_code ec;
  lt::add_torrent_params p = lt::parse_magnet_uri(std::string(uri), ec);
  if (ec) throw std::runtime_error("磁力链接无效：" + ec.message());
  std::string hash = hash_str(p.info_hashes);
  if (exists(hash)) return lossy(hash);

  p.save_path = std::string(save_path);
  request_save(ses_->add_torrent(std::move(p)));
  return lossy(hash);
}

rust::String Session::add_resume_data(rust::Slice<const std::uint8_t> data, bool paused) const {
  lt::error_code ec;
  lt::add_torrent_params p = lt::read_resume_data(as_span(data), ec);
  if (ec) throw std::runtime_error("断点数据损坏：" + ec.message());
  std::string hash = hash_str(p.info_hashes);
  if (paused) {
    // 只登记、不传输：应用层验证保存位置与任务资格后再恢复
    p.flags |= lt::torrent_flags::paused;
    p.flags &= ~lt::torrent_flags::auto_managed;
  }
  if (!exists(hash)) ses_->add_torrent(std::move(p));
  return lossy(hash);
}

rust::Vec<LtTorrent> Session::torrents() const {
  rust::Vec<LtTorrent> out;
  for (auto const& h : ses_->get_torrents()) {
    if (!h.is_valid() || speculative(h)) continue;
    lt::torrent_status const st = h.status();
    LtTorrent t;
    t.hash = lossy(hash_str(st.info_hashes));
    t.hash_v2 = st.info_hashes.has_v2() ? lossy(to_hex(st.info_hashes.v2)) : rust::String();
    t.finished = st.is_finished;
    t.name = lossy(st.name);
    switch (st.state) {
      case lt::torrent_status::checking_files:
      case lt::torrent_status::checking_resume_data: t.state = 0; break;
      case lt::torrent_status::finished: t.state = 2; break;
      case lt::torrent_status::seeding: t.state = 3; break;
      default: t.state = 1; break;
    }
    // 自动管理队列中暂时排队的任务不算「已暂停」
    t.paused = (st.flags & lt::torrent_flags::paused) && !(st.flags & lt::torrent_flags::auto_managed);
    t.queued = (st.flags & lt::torrent_flags::paused) && (st.flags & lt::torrent_flags::auto_managed);
    t.auto_managed = static_cast<bool>(st.flags & lt::torrent_flags::auto_managed);
    t.has_metadata = st.has_metadata;
    t.progress = st.progress;
    t.total_wanted = st.total_wanted;
    t.total_wanted_done = st.total_wanted_done;
    t.download_rate = st.download_payload_rate;
    t.upload_rate = st.upload_payload_rate;
    t.save_path = lossy(st.save_path);
    t.error = st.errc ? lossy(st.errc.message()) : rust::String();
    t.num_seeds = st.num_seeds;
    t.num_peers = st.num_peers;
    t.list_seeds = st.num_complete >= 0 ? st.num_complete : st.list_seeds;
    t.list_peers = st.num_incomplete >= 0 ? st.num_incomplete : st.list_peers;
    t.all_time_upload = st.all_time_upload;
    t.all_time_download = st.all_time_download;
    t.seeding_secs = static_cast<std::int64_t>(st.seeding_duration.count());
    t.tracker = lossy(st.current_tracker);
    {
      std::lock_guard<std::mutex> lock(net_mutex_);
      auto it = tracker_errors_.find(std::string(t.hash));
      t.tracker_error = it != tracker_errors_.end() ? lossy(it->second) : rust::String();
    }
    out.push_back(std::move(t));
  }
  return out;
}

static rust::Vec<LtFile> file_list(lt::torrent_handle const& h) {
  rust::Vec<LtFile> out;
  auto ti = h.torrent_file();
  if (!ti) return out; // 磁力任务尚未取得元数据
  auto const& fs = ti->files();
  std::vector<std::int64_t> progress;
  h.file_progress(progress, lt::torrent_handle::piece_granularity);
  std::vector<lt::download_priority_t> const prio = h.get_file_priorities();
  for (auto const i : fs.file_range()) {
    if (fs.pad_file_at(i)) continue;
    LtFile f;
    f.index = static_cast<int>(i);
    f.path = lossy(fs.file_path(i));
    f.size = fs.file_size(i);
    auto const idx = static_cast<std::size_t>(static_cast<int>(i));
    f.done = idx < progress.size() ? progress[idx] : 0;
    f.priority = idx < prio.size() ? static_cast<std::uint8_t>(prio[idx]) : std::uint8_t{4};
    out.push_back(std::move(f));
  }
  return out;
}

rust::Vec<LtFile> Session::files(rust::Str hash) const {
  return file_list(find(hash));
}

void Session::set_file_priorities(rust::Str hash, rust::Slice<const std::int32_t> indices,
                                  rust::Slice<const std::uint8_t> priorities) const {
  if (indices.size() != priorities.size()) throw std::runtime_error("文件优先级参数不匹配");
  auto h = find(hash);
  auto ti = h.torrent_file();
  if (!ti) throw std::runtime_error("尚未取得种子元数据");
  std::vector<lt::download_priority_t> prio = h.get_file_priorities();
  prio.resize(static_cast<std::size_t>(ti->num_files()), lt::default_priority);
  for (std::size_t k = 0; k < indices.size(); ++k) {
    auto const idx = static_cast<std::size_t>(indices[k]);
    if (idx >= prio.size()) throw std::runtime_error("文件序号超出范围");
    prio[idx] = lt::download_priority_t{priorities[k]};
  }
  h.prioritize_files(prio);
  request_save(h);
}

void Session::pause(rust::Str hash) const {
  auto h = find(hash);
  // 取消自动管理，否则队列管理器会再次启动它
  h.unset_flags(lt::torrent_flags::auto_managed);
  h.pause();
  request_save(h);
}

void Session::resume(rust::Str hash) const {
  auto h = find(hash);
  h.clear_error();
  h.set_flags(lt::torrent_flags::auto_managed);
  h.resume();
}

void Session::set_extra(rust::Str hash, bool extra) const {
  auto h = find(hash);
  if (extra) {
    // 不受自动队列管理：不占用、也不受同时下载数限制，直接开始传输
    h.unset_flags(lt::torrent_flags::auto_managed);
    h.resume();
  } else {
    // 回到自动队列，排在最前：它本就在下载，接替原来的名额而不是重新排队
    h.queue_position_top();
    h.set_flags(lt::torrent_flags::auto_managed);
  }
}

void Session::remove(rust::Str hash, bool delete_files) const {
  auto h = find(hash);
  ses_->remove_torrent(h, delete_files ? lt::session::delete_files : lt::remove_flags_t{});
}

rust::Vec<LtEvent> Session::pump(std::int32_t wait_ms) const {
  std::lock_guard<std::mutex> lock(alert_mutex_);
  rust::Vec<LtEvent> out;
  if (wait_ms > 0) ses_->wait_for_alert(std::chrono::milliseconds(wait_ms));
  std::vector<lt::alert*> alerts;
  ses_->pop_alerts(&alerts);
  for (lt::alert* a : alerts) {
    if (auto* r = lt::alert_cast<lt::save_resume_data_alert>(a)) {
      outstanding_.fetch_sub(1);
      std::vector<char> const buf = lt::write_resume_data_buf(r->params);
      LtEvent e;
      e.kind = 1;
      e.hash = lossy(hash_str(r->params.info_hashes));
      e.data.reserve(buf.size());
      for (char c : buf) e.data.push_back(static_cast<std::uint8_t>(c));
      out.push_back(std::move(e));
    } else if (auto* ss = lt::alert_cast<lt::session_stats_alert>(a)) {
      auto const counters = ss->counters();
      if (incoming_metric_ >= 0 && incoming_metric_ < static_cast<int>(counters.size()) && counters[incoming_metric_] > 0)
        has_incoming_.store(true);
    } else if (auto* ls = lt::alert_cast<lt::listen_succeeded_alert>(a)) {
      if (ls->socket_type == lt::socket_type_t::tcp) local_port_.store(ls->port);
      std::lock_guard<std::mutex> lock(net_mutex_);
      listen_error_.clear();
    } else if (auto* lf = lt::alert_cast<lt::listen_failed_alert>(a)) {
      std::lock_guard<std::mutex> lock(net_mutex_);
      listen_error_ = lf->message();
    } else if (auto* pm = lt::alert_cast<lt::portmap_alert>(a)) {
      mapped_port_.store(pm->external_port);
      std::lock_guard<std::mutex> lock(net_mutex_);
      mapping_error_.clear();
    } else if (auto* pe = lt::alert_cast<lt::portmap_error_alert>(a)) {
      std::lock_guard<std::mutex> lock(net_mutex_);
      if (mapped_port_.load() == 0) mapping_error_ = pe->message();
    } else if (auto* te = lt::alert_cast<lt::tracker_error_alert>(a)) {
      std::lock_guard<std::mutex> lock(net_mutex_);
      std::string msg = te->failure_reason();
      if (msg.empty()) msg = te->error.message();
      tracker_errors_[hash_str(te->handle.info_hashes())] = msg;
    } else if (lt::alert_cast<lt::save_resume_data_failed_alert>(a)) {
      outstanding_.fetch_sub(1);
    } else if (auto* rm = lt::alert_cast<lt::torrent_removed_alert>(a)) {
      {
        std::lock_guard<std::mutex> lock(net_mutex_);
        tracker_errors_.erase(hash_str(rm->info_hashes));
      }
      LtEvent e;
      e.kind = 2;
      e.hash = lossy(hash_str(rm->info_hashes));
      out.push_back(std::move(e));
    } else if (auto* md = lt::alert_cast<lt::metadata_received_alert>(a)) {
      request_save(md->handle);
    } else if (auto* fin = lt::alert_cast<lt::torrent_finished_alert>(a)) {
      request_save(fin->handle);
    } else if (a->category() & lt::alert_category::error) {
      LtEvent e;
      e.kind = 0;
      e.message = lossy(a->message());
      out.push_back(std::move(e));
    }
  }
  return out;
}

void Session::save_resume(bool all) const {
  for (auto const& h : ses_->get_torrents()) {
    if (!h.is_valid()) continue;
    if (!all && !h.need_save_resume_data()) continue;
    request_save(h);
  }
}

std::int32_t Session::outstanding() const { return outstanding_.load(); }

void Session::pause_session() const { ses_->pause(); }

// ses_->listen_port() 在 UPnP / NAT-PMP 映射成功后返回路由器分配的外部端口；这里要本机实际监听的端口
std::uint16_t Session::listen_port() const {
  int const local = local_port_.load();
  return local ? static_cast<std::uint16_t>(local) : ses_->listen_port();
}

void Session::post_stats() const { ses_->post_session_stats(); }

LtNetStatus Session::net_status() const {
  LtNetStatus s;
  s.listen_port = listen_port();
  s.has_incoming = has_incoming_.load();
  s.mapped_port = static_cast<std::uint16_t>(mapped_port_.load());
  std::lock_guard<std::mutex> lock(net_mutex_);
  s.listen_error = lossy(listen_error_);
  s.mapping_error = lossy(mapping_error_);
  return s;
}

void Session::connect_peer(rust::Str hash, rust::Str ip, std::uint16_t port) const {
  auto h = find(hash);
  h.connect_peer(lt::tcp::endpoint(lt::make_address(std::string(ip)), port));
}

static lt::add_torrent_params parse_source(rust::Slice<const std::uint8_t> data, rust::Str magnet) {
  lt::add_torrent_params p;
  if (data.size() > 0) {
    lt::error_code ec;
    auto ti = std::make_shared<lt::torrent_info>(as_span(data), ec, lt::from_span);
    if (ec) throw std::runtime_error("种子文件无效：" + ec.message());
    p.ti = std::move(ti);
  } else {
    lt::error_code ec;
    p = lt::parse_magnet_uri(std::string(magnet), ec);
    if (ec) throw std::runtime_error("磁力链接无效：" + ec.message());
  }
  return p;
}

rust::String source_hash(rust::Slice<const std::uint8_t> data, rust::Str magnet) {
  auto p = parse_source(data, magnet);
  return lossy(p.ti ? hash_str(p.ti->info_hashes()) : hash_str(p.info_hashes));
}

// Identity is the actual handle, even when a v2 magnet acquires a v1 hash.
// Do not persist candidates or expose them to regular sync / queue management.
bool Session::speculative(lt::torrent_handle const& h) const {
  std::lock_guard<std::mutex> lock(probe_mutex_);
  for (auto const& entry : probes_) if (*entry.second == h) return true;
  return false;
}

void Session::probe_begin(rust::Slice<const std::uint8_t> data, rust::Str magnet, rust::Str path) const {
  auto p = parse_source(data, magnet);
  p.save_path = std::string(path);
  // Get metadata first. Rust applies the same file plan as normal dispatch
  // before any speculative payload can be requested.
  p.flags |= lt::torrent_flags::duplicate_is_error | lt::torrent_flags::upload_mode;
  p.flags &= ~lt::torrent_flags::auto_managed;
  p.flags &= ~lt::torrent_flags::paused;
  std::lock_guard<std::mutex> lock(probe_mutex_);
  if (probes_.count(p.save_path)) throw std::runtime_error("测速目录已被占用");
  auto handle = std::make_shared<lt::torrent_handle>(ses_->add_torrent(std::move(p)));
  probes_.emplace(std::string(path), std::move(handle));
}

rust::Vec<LtFile> Session::probe_files(rust::Str path) const {
  std::lock_guard<std::mutex> lock(probe_mutex_);
  auto it = probes_.find(std::string(path));
  if (it == probes_.end()) return {};
  return file_list(*it->second);
}

void Session::probe_plan(rust::Str path, rust::Slice<const std::int32_t> skip) const {
  std::lock_guard<std::mutex> lock(probe_mutex_);
  auto it = probes_.find(std::string(path));
  if (it == probes_.end()) return;
  auto& h = *it->second;
  auto ti = h.torrent_file();
  if (!ti) throw std::runtime_error("尚未取得测速元数据");
  if (skip.size()) {
    std::vector<lt::download_priority_t> priorities(static_cast<std::size_t>(ti->num_files()), lt::default_priority);
    for (auto i : skip) priorities.at(static_cast<std::size_t>(i)) = lt::dont_download;
    h.prioritize_files(priorities);
  }
  h.unset_flags(lt::torrent_flags::upload_mode);
}

LtProbe Session::probe_status(rust::Str path) const {
  LtProbe out{};
  std::lock_guard<std::mutex> lock(probe_mutex_);
  auto it = probes_.find(std::string(path));
  if (it == probes_.end() || !it->second->is_valid()) return out;
  auto const& h = *it->second;
  auto const st = h.status();
  out.hash = lossy(hash_str(st.info_hashes));
  out.total = st.total_wanted;
  out.finished = st.has_metadata && st.is_finished;
  out.failed = bool(st.errc);
  if (auto ti = h.torrent_file()) {
    std::vector<std::int64_t> bytes;
    h.file_progress(bytes, lt::torrent_handle::piece_granularity);
    auto const priorities = h.get_file_priorities();
    for (auto i : ti->files().file_range()) {
      auto idx = static_cast<std::size_t>(static_cast<int>(i));
      if (!ti->files().pad_file_at(i) && idx < bytes.size() && (idx >= priorities.size() || priorities[idx] != lt::dont_download)) out.verified += bytes[idx];
    }
  }
  return out;
}

void Session::probe_hold(rust::Str path, bool blocked) const {
  std::lock_guard<std::mutex> lock(probe_mutex_);
  auto it = probes_.find(std::string(path));
  if (it == probes_.end()) return;
  // upload_mode cancels requests and disconnects WebSeeds. Keep the socket
  // during handoff, but stop requests outright on cancellation or disk denial.
  if (blocked) it->second->set_flags(lt::torrent_flags::upload_mode);
  else it->second->set_download_limit(1);
}

rust::String Session::probe_end(rust::Str path, bool promote, bool discard) const {
  std::unique_lock<std::mutex> lock(probe_mutex_);
  auto it = probes_.find(std::string(path));
  if (it == probes_.end()) return {};
  auto h = *it->second;
  if (!h.is_valid()) {
    probes_.erase(it);
    return {};
  }
  auto hash = hash_str(h.info_hashes());
  if (promote) {
    // Keep the same peers, requests, piece map and storage. Never pause or re-add.
    h.set_download_limit(0);
    h.unset_flags(lt::torrent_flags::upload_mode);
    h.set_flags(lt::torrent_flags::auto_managed);
  } else {
    ses_->remove_torrent(h, discard ? lt::session::delete_files : lt::remove_flags_t{});
  }
  probes_.erase(it);
  lock.unlock();
  if (promote) request_save(h);
  return lossy(hash);
}

rust::String Session::stream_add(rust::Slice<const std::uint8_t> data, rust::Str magnet, rust::Str save_path) const {
  auto p = parse_source(data, magnet);
  std::string hash = p.ti ? hash_str(p.ti->info_hashes()) : hash_str(p.info_hashes);
  if (exists(hash)) return lossy(hash);
  p.save_path = std::string(save_path);
  // 加入后只取元数据：所有文件默认不下载、不进自动队列，由应用层确认文件后再设优先级
  p.flags |= lt::torrent_flags::default_dont_download;
  p.flags &= ~lt::torrent_flags::auto_managed;
  p.flags &= ~lt::torrent_flags::paused;
  p.flags &= ~lt::torrent_flags::sequential_download;
  ses_->add_torrent(std::move(p));
  return lossy(hash);
}

LtStreamInfo Session::stream_info(rust::Str hash) const {
  auto h = find(hash);
  lt::torrent_status const st = h.status();
  LtStreamInfo out;
  out.has_metadata = st.has_metadata;
  out.name = lossy(st.name);
  out.payload = st.total_payload_download;
  out.download_rate = st.download_payload_rate;
  out.upload_rate = st.upload_payload_rate;
  out.num_peers = st.num_peers;
  out.num_seeds = st.num_seeds;
  out.error = st.errc ? lossy(st.errc.message()) : rust::String();
  out.save_path = lossy(st.save_path);
  out.piece_length = 0;
  out.num_pieces = 0;
  out.last_piece_size = 0;
  auto ti = h.torrent_file();
  if (!ti || !st.has_metadata) return out;
  out.has_web_seeds = !ti->web_seeds().empty();
  auto const& fs = ti->files();
  out.piece_length = fs.piece_length();
  out.num_pieces = fs.num_pieces();
  out.last_piece_size = out.num_pieces > 0 ? fs.piece_size(lt::piece_index_t{out.num_pieces - 1}) : 0;
  std::vector<lt::download_priority_t> const prio = h.get_file_priorities();
  for (auto const i : fs.file_range()) {
    LtStreamFile f;
    f.index = static_cast<int>(i);
    f.path = lossy(fs.file_path(i));
    f.size = fs.file_size(i);
    f.offset = fs.file_offset(i);
    f.pad = fs.pad_file_at(i);
    auto const idx = static_cast<std::size_t>(static_cast<int>(i));
    f.priority = idx < prio.size() ? static_cast<std::uint8_t>(prio[idx]) : std::uint8_t{0};
    out.files.push_back(std::move(f));
  }
  return out;
}

rust::Vec<std::uint8_t> Session::stream_have(rust::Str hash, std::int32_t first, std::int32_t last) const {
  auto h = find(hash);
  auto ti = h.torrent_file();
  rust::Vec<std::uint8_t> out;
  if (!ti) return out;
  int const n = ti->num_pieces();
  if (first < 0) first = 0;
  if (last >= n) last = n - 1;
  if (first > last) return out;
  auto const st = h.status(lt::torrent_handle::query_pieces);
  int const bits = st.pieces.size();
  out.reserve(static_cast<std::size_t>(last - first + 1));
  for (int i = first; i <= last; ++i) {
    out.push_back(i < bits && st.pieces.get_bit(lt::piece_index_t{i}) ? 1 : 0);
  }
  return out;
}

// Streaming handles are not auto-managed. Share verified pieces normally
// while downloading and after completion, even for unselected samples.
// seed_mode would incorrectly assume that the entire torrent is present.
void Session::stream_upload_only(rust::Str hash, bool enabled) const {
  auto h = find(hash);
  if (enabled) {
    h.set_flags(lt::torrent_flags::upload_mode);
  } else {
    h.unset_flags(lt::torrent_flags::upload_mode);
  }
}

void Session::stream_files(rust::Str hash, rust::Slice<const std::int32_t> wanted) const {
  auto h = find(hash);
  auto ti = h.torrent_file();
  if (!ti) throw std::runtime_error("尚未取得种子元数据");
  std::vector<lt::download_priority_t> prio(static_cast<std::size_t>(ti->num_files()), lt::dont_download);
  for (auto const idx : wanted) {
    if (idx < 0 || static_cast<std::size_t>(idx) >= prio.size()) throw std::runtime_error("文件序号超出范围");
    prio[static_cast<std::size_t>(idx)] = lt::default_priority;
  }
  h.prioritize_files(prio);
}

void Session::stream_deadlines(rust::Str hash, rust::Slice<const std::int32_t> pieces, rust::Slice<const std::int32_t> deadlines) const {
  if (pieces.size() != deadlines.size()) throw std::runtime_error("分片截止时间参数不匹配");
  auto h = find(hash);
  auto ti = h.torrent_file();
  if (!ti) return;
  int const n = ti->num_pieces();
  h.clear_piece_deadlines();
  for (std::size_t k = 0; k < pieces.size(); ++k) {
    if (pieces[k] < 0 || pieces[k] >= n) continue;
    lt::piece_index_t const idx{pieces[k]};
    if (h.have_piece(idx)) continue;
    h.set_piece_deadline(idx, deadlines[k]);
  }
}

rust::String lt_version() { return rust::String(LIBTORRENT_VERSION); }

std::unique_ptr<Session> new_session(LtSettings const& settings) {
  return std::make_unique<Session>(settings);
}

} // namespace aninest_lt
