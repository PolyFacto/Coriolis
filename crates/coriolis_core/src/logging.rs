//! Log output shared by every Coriolis program.
//!
//! Engine code emits events through `tracing`; this module decides where they
//! go. Libraries that still use the `log` crate are captured as well.

use thiserror::Error;
use tracing::Level;
use tracing_subscriber::util::SubscriberInitExt;

/// Most verbose level printed by a development build.
const DEVELOPMENT_MAX_LEVEL: Level = Level::DEBUG;

/// Most verbose level printed by a release build.
const RELEASE_MAX_LEVEL: Level = Level::INFO;

/// Failure to install the log output.
#[derive(Debug, Error)]
#[error("log output is already installed: {0}")]
pub struct LoggingError(#[from] tracing_subscriber::util::TryInitError);

/// Sends log events to the console for the rest of the program's life.
///
/// Development builds print debug events and above; release builds print
/// informational events and above.
///
/// # Errors
///
/// Fails when a log output has already been installed in this process.
pub fn init_console_logging() -> Result<(), LoggingError> {
    let max_level = if cfg!(debug_assertions) {
        DEVELOPMENT_MAX_LEVEL
    } else {
        RELEASE_MAX_LEVEL
    };
    tracing_subscriber::fmt()
        .with_max_level(max_level)
        .finish()
        .try_init()?;
    Ok(())
}
