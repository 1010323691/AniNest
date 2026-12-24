"""Run after npm run build: python3 tests/playback/server.py /path/to/clip.mp4 [dist]
Open http://127.0.0.1:18741/#/library/item?title=Fixture in one browser at a time.
Use a silent, seekable MP4 longer than 30 seconds. The fixture uses loopback only.
"""
import json
import mimetypes
import re
import sys
import time
from http import HTTPStatus
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
from urllib.parse import unquote, urlsplit

clip = Path(sys.argv[1]).read_bytes()
assets = Path(sys.argv[2] if len(sys.argv) > 2 else "dist").resolve()
fixture = Path(__file__).parent
# 与界面版本一致，否则页面会当成服务端升级过而自动刷新
VERSION = json.loads((fixture / "../../package.json").read_text(encoding="utf-8"))["version"]
file = dict(id=11, animeId=7, title="Fixture", episode=1, path="fixture.mp4", size=len(clip),
            source="import", addedAt="", position=7, duration=45, finished=False, missing=False)
episodes = [dict(key=f"ep:{n}", number=n, kind="ep", title=f"Fixture EP{n}", aired=True,
                 localMediaId=11 if n == 1 else None, localVersions=int(n == 1), progress=None) for n in (1, 2, 3)]
leases = {}
released = []
saves = []
probes = {}
sent = []
danmaku = [dict(time=i * 0.4, mode=1, color=0xFFFFFF if i % 5 else 0xFF6699, text=f"Fixture 弹幕 {i}") for i in range(75)] + [
    dict(time=8, mode=5, color=0x66CCFF, text="顶部弹幕"), dict(time=9, mode=4, color=0xFFCC00, text="底部弹幕"),
    dict(time=7.5, mode=1, color=0xFFFFFF, text="平台用户弹幕", source="aninest")]
scenario = "ok"
counter = 0


def command(cmd, arg):
    global counter
    if cmd == "get_settings":
        return dict(general=dict(watchMode="online", autoProbe=True, prefetchNext=True, language="en-US", theme="light"),
                    player=dict(resumePlayback=True, autoPlayNext=True), subscription=dict(sites=[]),
                    network={}, storage=dict(dirsConfirmed=True), download={}, notification={}, diagnostics={})
    if cmd == "get_app_info":
        return dict(name="AniNest", version=VERSION, onboarding=False)
    if cmd == "list_library_files":
        return [file, dict(file, id=13, episode=3, path="gone.mp4", missing=True)] if scenario == "bufferingNext" else [file]
    if cmd == "local_episode_available":
        return arg["episodeKey"] == "ep:1"
    if cmd == "get_anime":
        return dict(id=7, name="Fixture", nameCn="Fixture", tags=[], episodes=[], eps=3)
    if cmd == "get_play_catalog":
        return dict(animeId=7, episodes=episodes)
    if cmd == "get_episode_target":
        if scenario == "slowLookup" and arg["episodeKey"] == "ep:2":
            time.sleep(0.8)
        if arg["episodeKey"] == "ep:1":
            return dict(kind="local", mediaId=11)
        candidate = dict(id="candidate", title="Fixture.mp4", group="Fixture Source", site="Site A", alsoOn=["Site B"], publishedAt="2026-01-01T00:00:00Z",
                         trusted=True, version=1, resolution="1080p", matchState="single", groupEpisodes=[[1, 3]])
        rows = [candidate]
        if scenario == "bufferingFirst" and arg["episodeKey"] == "ep:2":
            rows.append(dict(candidate, id="other", group="Other Source"))
        if arg["episodeKey"] == "ep:3":
            rows = [dict(candidate, id="other", group="Other Source"),
                    dict(candidate, id="review", matchState="needsReview"), candidate]
        return dict(kind="candidates", status="ok", fetchedAt=int(time.time()), sources=[dict(ok=True)], candidates=rows)
    if cmd == "start_source_probe":
        probes[arg["requestId"]] = (arg["episodeKey"], 0)
        return dict(probeId=arg["requestId"], done=False, batch=0, items=[])
    if cmd == "get_source_probe":
        key = arg["probeId"]
        episode, previous = probes.get(key, ("", 0))
        current = min(3, previous + 1)
        if key in probes:
            probes[key] = (episode, current)
        ids = ["candidate"]
        if episode == "ep:3":
            ids = ["candidate", "other"] if current == 1 else ["other", "candidate"]
        items = [dict(candidateId=cid, state="measured" if current == 3 else "testing", rate=2000000-i*500000, margin=2-i,
                      peers=2, seeds=1, ready=True, recommended=i == 0) for i, cid in enumerate(ids)]
        return dict(probeId=key, done=current == 3, batch=1, batches=1, elapsedSecs=current * 8, items=items)
    if cmd == "cancel_source_probe":
        probes.pop(arg["probeId"], None)
        return None
    if cmd == "create_stream":
        counter += 1
        key = str(counter)
        lease = dict(playbackId=key, candidateId=arg["candidateId"], token="fixture", animeId=7, episodeKey=arg["episodeKey"],
                     phase="ready", file=dict(path="fixture.mp4"), options=[], subtitles=[], hostTimeUs=time.time_ns()//1000,
                     bufferedAhead=1000000, verifiedBytes=1500000, downloadRate=100000, peers=1, seeds=1)
        if scenario == "bufferingFirst" and arg["candidateId"] == "candidate":
            lease["phase"] = "buffering"
        if scenario == "late":
            time.sleep(1)
        leases[key] = lease
        return dict(kind="stream", lease=lease_view(lease))
    if cmd == "stream_heartbeat":
        return lease_view(leases[arg["playbackId"]])
    if cmd == "release_stream":
        released.append(arg["playbackId"])
    if cmd in ("save_episode_progress", "save_playback"):
        saves.append(arg)
        if cmd == "save_episode_progress":
            episode = next(e for e in episodes if e["key"] == arg["episodeKey"])
            episode["progress"] = dict(position=arg["position"], duration=arg["duration"], finished=arg["finished"])
        if cmd == "save_playback":
            file.update(position=arg["position"], finished=arg["finished"])
    if cmd == "cloud_status":
        return dict(available=scenario == "danmakuLogin", account=None)
    if cmd == "get_danmaku":
        # 只有弹幕场景返回弹幕，其他场景的播放页不出现弹幕层
        return dict(status="ok", comments=danmaku if scenario in ("danmaku", "danmakuLogin") else [])
    if cmd == "send_danmaku":
        sent.append(arg)
        return dict(time=arg["time"], mode=arg["mode"], color=arg["color"], text=arg["text"])
    if cmd == "get_skip_times":
        return dict(op=[1, 3], ed=None)
    if cmd == "check_update":
        return None
    if cmd == "get_watch_status":
        return dict(watchMode="online", gate="online", onlineSupported=True)
    return []


stalled = []


def lease_view(lease):
    phase = "buffering" if scenario == "bufferingNext" and lease["episodeKey"] == "ep:3" else lease["phase"]
    # The first ep:3 preload sees an empty swarm. Later ones are healthy.
    if scenario == "noPeersOnce" and lease["episodeKey"] == "ep:3" and stalled in ([], [lease["playbackId"]]):
        stalled[:] = [lease["playbackId"]]
        return dict(lease, phase="buffering", reason="noPeers", hostTimeUs=time.time_ns()//1000)
    return dict(lease, phase=phase, hostTimeUs=time.time_ns()//1000)


class Handler(BaseHTTPRequestHandler):
    def log_message(self, *args):
        pass

    def send(self, body, mime, status=200, headers=None):
        self.send_response(status)
        self.send_header("Content-Type", mime)
        self.send_header("Content-Length", str(len(body)))
        for k, v in (headers or {}).items():
            self.send_header(k, v)
        self.end_headers()
        try:
            if scenario == "slowRange" and self.path.startswith("/api/stream/") and mime == "video/mp4":
                # Leave a cold gap beyond the initial window. A seek gets its own delayed response.
                if self.headers.get("Range", "").startswith("bytes=0-") or not self.headers.get("Range"):
                    self.wfile.write(body[:1 << 20])
                    body = body[1 << 20:]
                if body:
                    time.sleep(1.2)
            self.wfile.write(body)
        except (BrokenPipeError, ConnectionResetError):
            pass

    def reply(self, obj):
        self.send(json.dumps(obj).encode(), "application/json")

    def do_POST(self):
        global scenario
        body = json.loads(self.rfile.read(int(self.headers.get("Content-Length", 0))) or b"{}")
        if self.path == "/fixture/result":
            print(json.dumps(body, ensure_ascii=False), flush=True)
            return self.reply({})
        if self.path == "/fixture/mode":
            scenario = body["mode"]
            return self.reply({})
        if self.path == "/api/invoke/stream_heartbeat" and body["playbackId"] not in leases:
            return self.send(b'{"code":"conflict","key":"streamExpired","message":"Expired"}', "application/json", 410)
        if scenario == "busyOnce" and self.path == "/api/invoke/create_stream" and body["episodeKey"] == "ep:3":
            scenario = "recovered"
            return self.send(b'{"code":"conflict","key":"onlineBusy","message":"Slot not released yet"}', "application/json", HTTPStatus.CONFLICT)
        # 接入云服务、未登录时发弹幕：后端要求登录（ADR 0012）
        if scenario == "danmakuLogin" and self.path == "/api/invoke/send_danmaku":
            return self.send('{"code":"validation","field":"cloudAccount","key":"cloudLoginRequired","message":"登录 AniNest 账号后才能发弹幕"}'.encode(), "application/json", HTTPStatus.BAD_REQUEST)
        if scenario == "full" and self.path == "/api/invoke/create_stream":
            return self.send(b'{"code":"conflict","key":"onlineBusy","message":"Fixture capacity reached"}', "application/json", HTTPStatus.CONFLICT)
        if self.path.startswith("/api/invoke/"):
            return self.reply(command(self.path.split("/")[-1], body))
        self.send_error(404)

    def do_GET(self):
        route = unquote(urlsplit(self.path).path)
        if route == "/api/auth/status":
            return self.reply(dict(authenticated=True, mode="stored"))
        if route == "/api/events":
            return self.send(b": fixture\n\n", "text/event-stream")
        if route == "/manifest.webmanifest":
            # 添加到主屏幕后直接打开夹具番剧（夹具没有发现页所需的接口）
            manifest = json.loads((assets / "manifest.webmanifest").read_text(encoding="utf-8"))
            manifest["start_url"] = "/#/library/item?title=Fixture"
            return self.send(json.dumps(manifest).encode(), "application/manifest+json")
        if route == "/fixture/state":
            return self.reply(dict(released=released, saves=saves, leases=leases, scenario=scenario, stalled=stalled, sent=sent))
        if route.startswith(("/api/stream/", "/api/media/")):
            if scenario == "bad" and route.startswith("/api/stream/"):
                return self.send(b"invalid media", "video/mp4")
            match = re.fullmatch(r"bytes=(\d+)-(\d*)", self.headers.get("Range", ""))
            start, end = (int(match[1]), int(match[2] or len(clip)-1)) if match else (0, len(clip)-1)
            end = min(end, len(clip)-1)
            if start > end:
                return self.send(b"", "video/mp4", 416, {"Content-Range": f"bytes */{len(clip)}"})
            headers = {"Accept-Ranges": "bytes"}
            if match:
                headers["Content-Range"] = f"bytes {start}-{end}/{len(clip)}"
            return self.send(clip[start:end+1], "video/mp4", 206 if match else 200, headers)
        if route == "/fixture/check.js":
            return self.send((fixture / "check.js").read_bytes(), "application/javascript")
        path = (assets / (route.lstrip("/") or "index.html")).resolve()
        if not path.is_relative_to(assets) or not path.is_file():
            return self.send_error(404)
        data = path.read_bytes()
        if path.name == "index.html":
            data = data.replace(b"</body>", b'<script type="module" src="/fixture/check.js"></script></body>')
        self.send(data, mimetypes.guess_type(path)[0] or "application/octet-stream")


ThreadingHTTPServer(("127.0.0.1", 18741), Handler).serve_forever()
