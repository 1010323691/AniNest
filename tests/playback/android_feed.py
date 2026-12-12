"""Serve a short, self-made clip as a private torrent and RSS feed over adb reverse."""
import hashlib
import re
import sys
from email.utils import formatdate
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
from xml.sax.saxutils import escape


def encode(value):
    if isinstance(value, int):
        return b"i%d" % value + b"e"
    if isinstance(value, bytes):
        return b"%d:" % len(value) + value
    return b"d" + b"".join(encode(k) + encode(v) for k, v in sorted(value.items())) + b"e"


clip = Path(sys.argv[1])
ext = clip.suffix.lower()
if ext not in (".mp4", ".mkv"):
    raise SystemExit("Expected a short .mp4 or .mkv test file")
data = clip.read_bytes()
name = "fixture" + ext
origin = "http://127.0.0.1:18846"
size = 256 * 1024
pieces = b"".join(hashlib.sha1(data[i:i + size]).digest() for i in range(0, len(data), size))
info = {b"name": name.encode(), b"length": len(data), b"piece length": size, b"pieces": pieces, b"private": 1}
torrent = encode({b"url-list": f"{origin}/{name}".encode(), b"info": info})
path = "/" + hashlib.sha1(encode(info)).hexdigest() + ".torrent"
title = escape(sys.argv[2])
feed = f"""<?xml version="1.0" encoding="UTF-8"?>
<rss version="2.0"><channel><title>Sample</title><item>
<title>[Fixture] {title} - 01 [1080p][简体][{ext[1:].upper()}]</title>
<link>{origin}{path}</link><guid>{origin}{path}</guid>
<pubDate>{formatdate(usegmt=True)}</pubDate>
<enclosure url="{origin}{path}" length="{len(data)}" type="application/x-bittorrent"/>
</item></channel></rss>""".encode()


class Handler(BaseHTTPRequestHandler):
    def do_GET(self):
        if self.path.startswith("/rss/search/"):
            self.reply(feed, "application/rss+xml; charset=utf-8")
        elif self.path == path:
            self.reply(torrent, "application/x-bittorrent")
        elif self.path == "/" + name:
            self.reply(data, "application/octet-stream")
        else:
            self.send_error(404)

    def reply(self, body, mime):
        match = re.fullmatch(r"bytes=(\d+)-(\d*)", self.headers.get("Range", ""))
        start, end = 0, len(body) - 1
        if match:
            start = int(match[1])
            end = min(end, int(match[2] or end))
            if start > end:
                return self.send_error(416)
        self.send_response(206 if match else 200)
        self.send_header("Content-Type", mime)
        self.send_header("Content-Length", str(end - start + 1))
        if match:
            self.send_header("Content-Range", f"bytes {start}-{end}/{len(body)}")
        self.end_headers()
        self.wfile.write(body[start:end + 1])


ThreadingHTTPServer(("127.0.0.1", 18846), Handler).serve_forever()
