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
    #[error("{message}")]
    Validation { field: String, message: String },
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
}

impl AppError {
    pub fn validation(field: impl Into<String>, message: impl Into<String>) -> Self {
        Self::Validation {
            field: field.into(),
            message: message.into(),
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
        let field = match self {
            Self::Validation { field, .. } => Some(field.as_str()),
            _ => None,
        };
        let mut s = serializer.serialize_struct("AppError", 3)?;
        s.serialize_field("code", self.code())?;
        s.serialize_field("message", &self.to_string())?;
        s.serialize_field("field", &field)?;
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
    }

    #[test]
    fn serializes_other_error_without_field() {
        let err = AppError::Platform("boom".into());
        let json = serde_json::to_value(&err).expect("serialize");
        assert_eq!(json["code"], "platform");
        assert!(json["field"].is_null());
    }
}
