//! Rolling daily file logging.

use std::path::Path;

use thiserror::Error;
use tracing_appender::non_blocking::WorkerGuard;
use tracing_appender::rolling::{Builder, Rotation};
use tracing_subscriber::EnvFilter;
use tracing_subscriber::util::SubscriberInitExt;

const DEFAULT_FILTER: &str = "info,sermocino=debug,sermocino_core=debug";
const FILE_PREFIX: &str = "sermocino";
const MAX_LOG_FILES: usize = 14;

#[derive(Debug, Error)]
pub enum LoggingError {
    #[error("could not set up the log file writer: {0}")]
    Appender(#[from] tracing_appender::rolling::InitError),
    #[error("logging was already initialised in this process")]
    AlreadyInitialised,
}

/// Keeps the background log writer alive. Dropping it flushes pending logs.
#[must_use = "dropping the guard stops logging and flushes the file"]
pub struct LogGuard {
    _worker: WorkerGuard,
}

/// Installs the global subscriber, writing daily-rolling files into `logs_dir`.
pub fn init_logging(logs_dir: &Path) -> Result<LogGuard, LoggingError> {
    let appender = Builder::new()
        .rotation(Rotation::DAILY)
        .filename_prefix(FILE_PREFIX)
        .filename_suffix("log")
        .max_log_files(MAX_LOG_FILES)
        .build(logs_dir)?;
    let (writer, worker) = tracing_appender::non_blocking(appender);

    let filter =
        EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new(DEFAULT_FILTER));

    tracing_subscriber::fmt()
        .with_env_filter(filter)
        .with_writer(writer)
        .with_ansi(false)
        .finish()
        .try_init()
        .map_err(|_| LoggingError::AlreadyInitialised)?;

    Ok(LogGuard { _worker: worker })
}
