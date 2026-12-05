//! 统一错误类型。所有 IPC 命令返回 `AppResult<T>`，前端收到 `{ code, message, field? }`。

use serde::ser::SerializeStruct;

pub type AppResult<T> = Result<T, AppError>;

#[derive(Debug, thiserror::Error)]
pub enum AppError {
    #[error("数据库错误：{0}")]
    Database(#[from] sqlx::Error),
    #[error("数据库迁移失败：{0}")]
    Migrate(#[from] sqlx::migrate::MigrateError),
    #[error("文件操作失败：{0}")]
    Io(#[from] std::io::Error),
    #[error("数据格式错误：{0}")]
    Serde(#[from] serde_json::Error),
    /// `key` / `params`：界面按当前语言翻译的文案键（`errors.<key>`）与插值参数；没有键时显示 `message`
    #[error("{message}")]
    Validation {
        field: String,
        message: String,
        key: Option<&'static str>,
        params: Vec<(&'static str, String)>,
    },
    #[error("{0}")]
    Platform(String),
    #[error("{0}")]
    Network(String),
    #[error("未找到")]
    NotFound,
    #[error("{0}")]
    Conflict(String),
    #[error("操作已取消")]
    Cancelled,
    /// 带翻译键的其他错误；`code` 沿用上面各类的错误码
    #[error("{message}")]
    Localized { code: &'static str, key: &'static str, message: String },
}

impl AppError {
    pub fn validation(field: impl Into<String>, message: impl Into<String>) -> Self {
        Self::Validation {
            field: field.into(),
            message: message.into(),
            key: None,
            params: Vec::new(),
        }
    }

    /// 可翻译的校验错误：`message` 为中文原文（日志与旧界面用），界面优先按 `errors.<key>` 显示
    pub fn validation_t(field: impl Into<String>, key: &'static str, params: &[(&'static str, String)], message: impl Into<String>) -> Self {
        Self::Validation {
            field: field.into(),
            message: message.into(),
            key: Some(key),
            params: params.to_vec(),
        }
    }

    /// 可翻译的冲突提示（用户操作不被允许、需要按提示处理的情况）
    pub fn conflict_t(key: &'static str, message: impl Into<String>) -> Self {
        Self::Localized {
            code: "conflict",
            key,
            message: message.into(),
        }
    }

    /// 复制一份同样的错误（数据库、文件等底层错误不能复制，转成同样文案的网络错误），
    /// 供排队等同一请求的调用方沿用先到者的失败
    pub fn replicate(&self) -> Self {
        match self {
            Self::Validation { field, message, key, params } => Self::Validation {
                field: field.clone(),
                message: message.clone(),
                key: *key,
                params: params.clone(),
            },
            Self::Platform(m) => Self::Platform(m.clone()),
            Self::Network(m) => Self::Network(m.clone()),
            Self::NotFound => Self::NotFound,
            Self::Conflict(m) => Self::Conflict(m.clone()),
            Self::Cancelled => Self::Cancelled,
            Self::Localized { code, key, message } => Self::Localized {
                code,
                key,
                message: message.clone(),
            },
            other => Self::Network(other.to_string()),
        }
    }

    pub fn code(&self) -> &'static str {
        match self {
            Self::Database(_) | Self::Migrate(_) => "database",
            Self::Io(_) => "io",
            Self::Serde(_) => "serde",
            Self::Validation { .. } => "validation",
            Self::Platform(_) => "platform",
            Self::Network(_) => "network",
            Self::NotFound => "notFound",
            Self::Conflict(_) => "conflict",
            Self::Cancelled => "cancelled",
            Self::Localized { code, .. } => code,
        }
    }
}

#[cfg(feature = "desktop")]
impl From<tauri::Error> for AppError {
    fn from(err: tauri::Error) -> Self {
        Self::Platform(err.to_string())
    }
}

impl serde::Serialize for AppError {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let (field, key, params) = match self {
            Self::Validation { field, key, params, .. } => (Some(field.as_str()), *key, params.as_slice()),
            Self::Localized { key, .. } => (None, Some(*key), &[][..]),
            _ => (None, None, &[][..]),
        };
        let params: serde_json::Map<String, serde_json::Value> = params.iter().map(|(k, v)| ((*k).to_owned(), serde_json::Value::String(v.clone()))).collect();
        let mut s = serializer.serialize_struct("AppError", 5)?;
        s.serialize_field("code", self.code())?;
        s.serialize_field("message", &self.to_string())?;
        s.serialize_field("field", &field)?;
        s.serialize_field("key", &key)?;
        s.serialize_field("params", &params)?;
        s.end()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn serializes_validation_error_with_field() {
        let err = AppError::validation("network.proxyUrl", "代理地址无效");
        let json = serde_json::to_value(&err).expect("serialize");
        assert_eq!(json["code"], "validation");
        assert_eq!(json["field"], "network.proxyUrl");
        assert_eq!(json["message"], "代理地址无效");
        assert!(json["key"].is_null());
    }

    #[test]
    fn serializes_translation_key_and_params() {
        let err = AppError::validation_t("subscription.sites", "siteInvalid", &[("name", "甲".into())], "资源站「甲」的地址无效");
        let json = serde_json::to_value(&err).expect("serialize");
        assert_eq!(json["key"], "siteInvalid");
        assert_eq!(json["params"]["name"], "甲");
        assert_eq!(json["message"], "资源站「甲」的地址无效");
        let json = serde_json::to_value(AppError::conflict_t("x", "冲突")).expect("serialize");
        assert_eq!(json["code"], "conflict");
        assert_eq!(json["key"], "x");
    }

    #[test]
    fn serializes_other_error_without_field() {
        let err = AppError::Platform("boom".into());
        let json = serde_json::to_value(&err).expect("serialize");
        assert_eq!(json["code"], "platform");
        assert!(json["field"].is_null());
    }
}
