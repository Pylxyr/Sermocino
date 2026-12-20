//! Rolling daily file logging.

use std::io;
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
    #[error("could not create the log folder: {0}")]
    Io(#[from] io::Error),
}

/// Keeps the background log writer alive. Dropping it flushes pending logs.
#[must_use = "dropping the guard stops logging and flushes the file"]
pub struct LogGuard {
    _worker: WorkerGuard,
}

/// Builds the log filter from the value of `RUST_LOG` (`None` when unset).
/// An unset or invalid value gives the default filter; an invalid one also
/// returns a warning for the caller to log once logging is running.
pub fn filter_from(value: Option<&str>) -> (EnvFilter, Option<String>) {
    let Some(value) = value else {
        return (EnvFilter::new(DEFAULT_FILTER), None);
    };
    match EnvFilter::try_new(value) {
        Ok(filter) => (filter, None),
        Err(err) => (
            EnvFilter::new(DEFAULT_FILTER),
            Some(format!(
                "RUST_LOG is not valid ({err}); using the default filter"
            )),
        ),
    }
}

/// Installs the global subscriber, writing daily-rolling files into `logs_dir`
/// (created if missing). A second call fails before touching the disk.
pub fn init_logging(logs_dir: &Path) -> Result<LogGuard, LoggingError> {
    if tracing::dispatcher::has_been_set() {
        return Err(LoggingError::AlreadyInitialised);
    }
    std::fs::create_dir_all(logs_dir)?;
    let appender = Builder::new()
        .rotation(Rotation::DAILY)
        .filename_prefix(FILE_PREFIX)
        .filename_suffix("log")
        .max_log_files(MAX_LOG_FILES)
        .build(logs_dir)?;
    let (writer, worker) = tracing_appender::non_blocking(appender);

    let (filter, warning) = filter_from(std::env::var("RUST_LOG").ok().as_deref());

    tracing_subscriber::fmt()
        .with_env_filter(filter)
        .with_writer(writer)
        .with_ansi(false)
        .finish()
        .try_init()
        .map_err(|_| LoggingError::AlreadyInitialised)?;

    if let Some(warning) = warning {
        tracing::warn!("{warning}");
    }
    Ok(LogGuard { _worker: worker })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn no_value_uses_the_default_filter_quietly() {
        let (filter, warning) = filter_from(None);
        assert_eq!(
            filter.to_string(),
            EnvFilter::new(DEFAULT_FILTER).to_string()
        );
        assert!(warning.is_none());
    }

    #[test]
    fn a_valid_value_is_used() {
        let (filter, warning) = filter_from(Some("warn"));
        assert_eq!(filter.to_string(), EnvFilter::new("warn").to_string());
        assert!(warning.is_none());
    }

    #[test]
    fn an_invalid_value_falls_back_with_a_warning() {
        let (filter, warning) = filter_from(Some("info,[[["));
        assert_eq!(
            filter.to_string(),
            EnvFilter::new(DEFAULT_FILTER).to_string()
        );
        assert!(warning.unwrap().starts_with("RUST_LOG is not valid ("));
    }
}
