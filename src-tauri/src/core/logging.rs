//! 结构化日志：控制台 + 按天滚动的文件日志（保留 7 份），日志级别可在运行时调整。

use std::path::Path;

use tracing_appender::non_blocking::WorkerGuard;
use tracing_appender::rolling::{Builder, Rotation};
use tracing_subscriber::layer::SubscriberExt;
use tracing_subscriber::util::SubscriberInitExt;
use tracing_subscriber::{EnvFilter, Registry, fmt, reload};

use super::{AppError, AppResult};
use crate::config::LogLevel;

pub struct LogHandle {
    reload: reload::Handle<EnvFilter, Registry>,
    _guard: WorkerGuard,
}

impl LogHandle {
    /// 测试用：不注册全局订阅者、不写文件的空句柄
    #[cfg(test)]
    pub fn for_test() -> Self {
        let (_filter, reload) = reload::Layer::new(filter_for(LogLevel::Info));
        let (_writer, guard) = tracing_appender::non_blocking(std::io::sink());
        Self { reload, _guard: guard }
    }

    pub fn set_level(&self, level: LogLevel) -> AppResult<()> {
        self.reload
            .reload(filter_for(level))
            .map_err(|e| AppError::Platform(format!("调整日志级别失败：{e}")))
    }
}

fn filter_for(level: LogLevel) -> EnvFilter {
    // 第三方库保持 warn，避免刷屏；本应用使用用户选择的级别。
    EnvFilter::new(format!("warn,aninest={0},aninest_lib={0}", level.as_str()))
}

pub fn init(log_dir: &Path, level: LogLevel) -> AppResult<LogHandle> {
    let appender = Builder::new()
        .rotation(Rotation::DAILY)
        .filename_prefix("aninest")
        .filename_suffix("log")
        .max_log_files(7)
        .build(log_dir)
        .map_err(|e| AppError::Platform(format!("初始化日志文件失败：{e}")))?;
    let (writer, guard) = tracing_appender::non_blocking(appender);
    let (filter, reload) = reload::Layer::new(filter_for(level));

    tracing_subscriber::registry()
        .with(filter)
        .with(fmt::layer().with_writer(std::io::stderr))
        .with(fmt::layer().with_ansi(false).with_writer(writer))
        .try_init()
        .map_err(|e| AppError::Platform(format!("初始化日志失败：{e}")))?;

    Ok(LogHandle { reload, _guard: guard })
}
