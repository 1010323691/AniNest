# AniNest 云服务接口（v1）

服务端闭源，本文是客户端使用的公开接口。所有响应为 JSON；错误为 `{"error": {"code", "message"}}`。客户端遇到任何失败都应降级，不影响本地功能。

## 设备

`POST /v1/devices`，请求 `{"platform": "macos", "appVersion": "1.2.0"}`，返回 `{"deviceId": "<uuid>", "token": "<令牌>"}`。之后的请求带请求头 `X-Device-Token`。令牌无效时返回 401，客户端重新登记。登记按 IP 限流（429）。

## 弹幕

`GET /v1/danmaku/{subjectId}/{episodeKey}?sort=<Bangumi 章节绝对序号>`

- `subjectId`：Bangumi 条目 ID；`episodeKey`：`ep:12`、`sp:1`（特别篇暂不匹配）。
- `sort` 可选：续作在弹弹play沿用总集数编号时的第二候选。
- 返回 `{"status": "ok" | "unmatched" | "unconfigured" | "failed", "comments": [{"time": 秒, "mode": 1|4|5, "color": 0xRRGGBB, "text": "…", "source": "dandan" | "aninest"}]}`。
- `unconfigured`、`failed` 表示服务端暂时给不出，客户端用本机旧副本或其他来源。
- 按设备与 IP 限流（429）。

## 健康检查

`GET /healthz` 返回 `ok`。
