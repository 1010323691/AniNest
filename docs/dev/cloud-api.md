# AniNest 云服务接口（v1）

服务端闭源，本文是客户端使用的公开接口。所有响应为 JSON；错误为 `{"error": {"code", "message"}}`。客户端遇到任何失败都应降级，不影响本地功能。客户端按 `code` 显示本地化文案（`errors.cloud*`），未知错误码按状态码给通用提示。客户端不跟随重定向，3xx 按失败处理。

## 访问条件

弹幕接口（读和发）都要登录，未登录返回 401 `session_invalid`。不登录只能用设备登记、心跳、获取验证码、注册、登录和改密码。

## 设备

`POST /v1/devices`，请求 `{"platform": "macos", "appVersion": "1.2.0"}`，返回 `{"deviceId": "<uuid>", "token": "<令牌>"}`。之后所有接口（包括 `/v1/me`）都带请求头 `X-Device-Token`。令牌无效时返回 401，客户端重新登记。所有请求先按 IP、再按设备限流，超出返回 429 `rate_limited`；登记、注册与登录另有更严的 IP 限流。

## 心跳

`POST /v1/ping`（带设备令牌，可带登录令牌）返回 204。客户端界面在前台时每 2 分钟一次，服务端据此统计在线人数（5 分钟内有请求算在线）。

## 账号

登录状态不过期，只有退出或服务端吊销才失效。登录令牌放在请求头 `Authorization: Bearer <令牌>`，同时仍带设备令牌。

- `POST /v1/auth/code` `{email, purpose}`：把 6 位验证码发到邮箱，`purpose` 为 `register`（注册）或 `reset`（忘记密码、改密码），返回 204。不透露邮箱是否注册过：用已注册的邮箱要注册码时，邮件里说明已注册；没注册的邮箱要改密码时不发信，返回都一样。验证码 10 分钟内有效，只能用一次，输错 5 次作废，重新获取后旧的作废。邮箱格式不对返回 400 `invalid_email`；同一邮箱同一用途每分钟一次，每个 IP、每个邮箱每天有上限，超出返回 429 `rate_limited`；服务端发不了邮件时返回 503 `mail_unavailable`。
- `POST /v1/auth/register` `{email, password, displayName, code}`：密码 8–128 字符，昵称 1–20 字符；验证码不对或过期返回 400 `invalid_code`；邮箱已注册返回 409 `email_taken`；每个 IP 每天的注册数和尝试次数、全站每天的注册总数都有上限，超出返回 429 `rate_limited`。
- `POST /v1/auth/login` `{email, password}`：密码不对返回 401 `invalid_credentials`；同一邮箱在同一 IP 尝试过多，或同一 IP 当天输错过多，返回 429 `rate_limited`。
- `POST /v1/auth/reset` `{email, code, password}`：用验证码设新密码，忘记密码与登录后改密码共用。成功后这个账号在所有设备上的登录全部失效，当前设备得到新的登录令牌。验证码不对或过期返回 400 `invalid_code`。
- 以上三个（注册、登录、改密码）都返回 `{"token": "<登录令牌>", "user": {"id", "email", "displayName"}}`，并把这台设备记为该账号登录中。
- `POST /v1/auth/logout` 吊销当前登录令牌，返回 204。
- `GET /v1/me` 返回当前账号。登录令牌无效时返回 401 `session_invalid`（区别于设备令牌无效的 `unauthorized`）。

## 弹幕

`GET /v1/danmaku/{subjectId}/{episodeKey}?sort=<Bangumi 章节绝对序号>`（需要登录）

- `subjectId`：Bangumi 条目 ID；`episodeKey`：`ep:12`、`sp:1`（特别篇暂不匹配）。
- `sort` 可选：续作在弹弹play沿用总集数编号时的第二候选。
- 返回 `{"status": "ok" | "unmatched" | "unconfigured" | "failed", "comments": [{"time": 秒, "mode": 1|4|5, "color": 0xRRGGBB, "text": "…", "source": "dandan" | "aninest", "id"?, "user"?}]}`。`aninest` 是平台用户弹幕，带编号与发送者昵称。
- `status` 只描述弹弹play部分；平台用户弹幕总是合并在 `comments` 里。`unconfigured`、`failed` 且没有任何弹幕时，客户端用本机旧副本或其他来源。

`POST /v1/danmaku/{subjectId}/{episodeKey}`（需要登录）发平台弹幕，请求 `{time, mode, color, text, clientId}`，`clientId` 为客户端生成的 UUID，重试时不重复保存。返回保存后的那条弹幕。先发后管：所有人立即可见，管理员可下架；被封禁的账号返回 403 `banned`，其弹幕对所有人隐藏。按账号限流。今天发的弹幕已达上限返回 403 `daily_limit`；这一集发的弹幕已够多返回 403 `episode_limit`；同一 `clientId` 用于另一集返回 409 `client_id_reused`（客户端缺陷，按通用失败提示）。命中屏蔽词的弹幕照常返回成功，由服务端静默隐藏。

## 追番与进度同步

需要登录。每个账号一条递增的版本号 `rev`，每条内容记着最后一次改动的版本；`generation` 标识这份云端数据，服务端从备份恢复后会更换，客户端发现变了就从头拉取并按第一次同步合并。按账号限流，不计入在线与活跃。

- `GET /v1/sync?since=<rev>` 返回 `{"generation", "rev", "next", "more", "items": [{"kind", "subjectId", "episodeKey", "rev", "data"}]}`，按 `rev` 升序，每页最多 500 条；`more` 为真时用 `next` 继续取。
- `POST /v1/sync`，请求 `{"items": [{"kind", "subjectId", "episodeKey", "baseRev", "data"}]}`，每次最多 500 条、512 KB。`baseRev` 是客户端见过的最新版本（没有填 0）。返回 `{"generation", "prevRev", "rev", "results": [...]}`，`results` 与请求逐条对应：
  - `{"status": "ok", "rev"}` 已保存；内容与云端相同时也返回 `ok`，重复提交没有副作用。
  - `{"status": "conflict", "item"}` 云端已有更新的内容，合并后用新的 `baseRev` 再提交。
  - `{"status": "rejected", "code"}` 内容不合规或条数已满，内容没变时不要重试。
  - `prevRev` 等于客户端的位置时，说明期间没有别的设备提交，可以直接把位置推进到 `rev`。

`kind` 为 `follow` 时 `episodeKey` 为空，`data` 是追番与它的设置，取消追番为 `null`；为 `progress` 时 `episodeKey` 是 `ep:12`、`sp:1`，`data` 是 `{"position", "duration", "finished", "updatedAt"}`。服务端只检查大小与基本格式，不解释内容；客户端跳过不认识的种类，并原样保留 `follow` 里不认识的字段。合并规则见 [ADR 0012](adr/0012-cloud-service.md)。

## 健康检查

`GET /healthz` 返回 `ok`。
