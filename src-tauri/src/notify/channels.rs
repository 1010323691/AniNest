//! 各推送渠道的请求格式。请求先组装成 [`Outgoing`]（可单测），再经共用的网络客户端发出（走设置里的代理）。
//! 地址里可能带令牌：错误信息与日志里都不写地址。

use serde_json::{Value, json};

use super::{Channel, Message};
use crate::config::NotificationSettings;
use crate::core::host::Host;
use crate::core::{AppError, AppResult};

const TELEGRAM_API: &str = "https://api.telegram.org";
const APP: &str = "AniNest";

/// 一次推送请求：POST JSON
#[derive(Debug, Clone, PartialEq)]
pub struct Outgoing {
    pub url: String,
    pub body: Value,
    pub bearer: Option<String>,
    /// 判断服务是否接受：HTTP 成功之外，有的服务在正文里报错
    pub check: Check,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Check {
    /// 只看 HTTP 状态码
    Status,
    /// Telegram：`{"ok": true}`，失败时 `description` 是原因
    TelegramOk,
    /// Bark：`{"code": 200}`，失败时 `message` 是原因
    BarkCode,
    /// Server酱：`{"code": 0}`，失败时 `message` 是原因
    ServerChanCode,
}

/// 组装请求；系统通知不走网络，返回 `None`
pub fn build(n: &NotificationSettings, channel: Channel, msg: &Message) -> AppResult<Option<Outgoing>> {
    let text = format!("{}\n{}", msg.title, msg.body);
    let out = match channel {
        Channel::System => return Ok(None),
        Channel::Telegram => {
            let base = if n.telegram.api_url.is_empty() {
                TELEGRAM_API
            } else {
                n.telegram.api_url.as_str()
            };
            Outgoing {
                url: format!("{base}/bot{}/sendMessage", n.telegram.bot_token),
                body: json!({ "chat_id": n.telegram.chat_id, "text": text, "disable_web_page_preview": true }),
                bearer: None,
                check: Check::TelegramOk,
            }
        }
        Channel::Bark => Outgoing {
            url: format!("{}/push", n.bark.server_url),
            body: json!({ "device_key": n.bark.device_key, "title": msg.title, "body": msg.body, "group": APP }),
            bearer: None,
            check: Check::BarkCode,
        },
        Channel::Ntfy => Outgoing {
            // JSON 发布：标题可以是中文（请求头里的 Title 只能是 ASCII）
            url: n.ntfy.server_url.clone(),
            body: json!({ "topic": n.ntfy.topic, "title": msg.title, "message": msg.body, "tags": [msg.kind] }),
            bearer: (!n.ntfy.token.is_empty()).then(|| n.ntfy.token.clone()),
            check: Check::Status,
        },
        Channel::ServerChan => Outgoing {
            url: server_chan_url(&n.server_chan.send_key)?,
            body: json!({ "title": msg.title, "desp": msg.body }),
            bearer: None,
            check: Check::ServerChanCode,
        },
        Channel::Webhook => Outgoing {
            url: n.webhook.url.clone(),
            body: json!({
                "app": APP,
                "event": msg.kind,
                "title": msg.title,
                "body": msg.body,
                "text": text,
                "timestamp": chrono::Utc::now().timestamp(),
            }),
            bearer: None,
            check: Check::Status,
        },
    };
    Ok(Some(out))
}

/// Server酱：Turbo 版 `SCT…` 发到 sctapi.ftqq.com；Server酱³ `sctp<数字>t…` 发到 `<数字>.push.ft07.com`
fn server_chan_url(key: &str) -> AppResult<String> {
    if let Some(rest) = key.strip_prefix("sctp") {
        let uid: String = rest.chars().take_while(char::is_ascii_digit).collect();
        if uid.is_empty() {
            return Err(AppError::validation("notification.serverChan", "SendKey 格式无效"));
        }
        return Ok(format!("https://{uid}.push.ft07.com/send/{key}.send"));
    }
    if key.is_empty() || !key.chars().all(|c| c.is_ascii_alphanumeric()) {
        return Err(AppError::validation("notification.serverChan", "SendKey 格式无效"));
    }
    Ok(format!("https://sctapi.ftqq.com/{key}.send"))
}

/// 按服务的约定判断是否送达，失败时取出服务给的原因
pub fn verdict(check: Check, status: u16, body: &str) -> AppResult<()> {
    let json: Option<Value> = serde_json::from_str(body).ok();
    let field = |k: &str| json.as_ref().and_then(|j| j.get(k)).and_then(Value::as_str).map(str::to_owned);
    let ok = (200..300).contains(&status)
        && match check {
            Check::Status => true,
            Check::TelegramOk => json.as_ref().and_then(|j| j.get("ok")).and_then(Value::as_bool) == Some(true),
            Check::BarkCode => json.as_ref().and_then(|j| j.get("code")).and_then(Value::as_i64) == Some(200),
            Check::ServerChanCode => json.as_ref().and_then(|j| j.get("code")).and_then(Value::as_i64) == Some(0),
        };
    if ok {
        return Ok(());
    }
    let reason = field("description").or_else(|| field("message")).or_else(|| field("error")).unwrap_or_default();
    let reason: String = reason.chars().take(200).collect();
    Err(AppError::Network(if reason.is_empty() {
        format!("推送失败（HTTP {status}）")
    } else {
        format!("推送失败（HTTP {status}）：{reason}")
    }))
}

pub async fn send(host: &Host, n: &NotificationSettings, channel: Channel, msg: &Message) -> AppResult<()> {
    let Some(out) = build(n, channel, msg)? else {
        return host.platform().system_notify(&msg.title, &msg.body);
    };
    let Outgoing { url, body, bearer, check } = out;
    let (status, text) = host
        .http
        .send_once(move |c| {
            let req = c.post(url).json(&body);
            match bearer {
                Some(t) => req.bearer_auth(t),
                None => req,
            }
        })
        .await?;
    verdict(check, status, &text)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn msg() -> Message {
        Message {
            kind: "libraryAdded",
            title: "新集已入库".into(),
            body: "芙莉莲 第 3 集".into(),
        }
    }

    #[test]
    fn builds_requests_for_each_channel() {
        let mut n = NotificationSettings::default();
        n.telegram.bot_token = "123:abc".into();
        n.telegram.chat_id = "-100".into();
        let t = build(&n, Channel::Telegram, &msg()).unwrap().unwrap();
        assert_eq!(t.url, "https://api.telegram.org/bot123:abc/sendMessage");
        assert_eq!(t.body["chat_id"], "-100");
        assert_eq!(t.body["text"], "新集已入库\n芙莉莲 第 3 集");
        n.telegram.api_url = "https://tg.example.com".into();
        assert!(
            build(&n, Channel::Telegram, &msg())
                .unwrap()
                .unwrap()
                .url
                .starts_with("https://tg.example.com/bot")
        );

        n.bark.device_key = "K".into();
        let b = build(&n, Channel::Bark, &msg()).unwrap().unwrap();
        assert_eq!((b.url.as_str(), &b.body["device_key"]), ("https://api.day.app/push", &json!("K")));

        n.ntfy.topic = "anime".into();
        let f = build(&n, Channel::Ntfy, &msg()).unwrap().unwrap();
        assert_eq!((f.url.as_str(), f.bearer.as_deref()), ("https://ntfy.sh", None));
        assert_eq!(f.body["topic"], "anime");
        n.ntfy.token = "tk".into();
        assert_eq!(build(&n, Channel::Ntfy, &msg()).unwrap().unwrap().bearer.as_deref(), Some("tk"));

        n.webhook.url = "https://hook.example.com/x".into();
        let w = build(&n, Channel::Webhook, &msg()).unwrap().unwrap();
        assert_eq!(w.body["event"], "libraryAdded");
        assert_eq!(w.body["app"], "AniNest");
        assert!(build(&n, Channel::System, &msg()).unwrap().is_none());
    }

    #[test]
    fn server_chan_urls() {
        assert_eq!(server_chan_url("SCT12345abc").unwrap(), "https://sctapi.ftqq.com/SCT12345abc.send");
        assert_eq!(server_chan_url("sctp888tAbC").unwrap(), "https://888.push.ft07.com/send/sctp888tAbC.send");
        assert!(server_chan_url("sctpxyz").is_err());
        assert!(server_chan_url("../x").is_err());
    }

    #[test]
    fn verdict_reads_service_errors() {
        assert!(verdict(Check::Status, 204, "").is_ok());
        assert!(verdict(Check::TelegramOk, 200, r#"{"ok":true}"#).is_ok());
        let e = verdict(Check::TelegramOk, 400, r#"{"ok":false,"description":"Bad Request: chat not found"}"#).unwrap_err();
        assert!(e.to_string().contains("chat not found"), "{e}");
        assert!(verdict(Check::BarkCode, 200, r#"{"code":400,"message":"failed to get device token"}"#).is_err());
        assert!(verdict(Check::BarkCode, 200, r#"{"code":200}"#).is_ok());
        assert!(verdict(Check::ServerChanCode, 200, r#"{"code":0}"#).is_ok());
        assert!(verdict(Check::ServerChanCode, 200, r#"{"code":40001,"message":"bad key"}"#).is_err());
        assert_eq!(verdict(Check::Status, 500, "oops").unwrap_err().to_string(), "推送失败（HTTP 500）");
    }
}
