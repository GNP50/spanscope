//! Capture and output configuration. Call [`ConfigBuilder::init`] before the first span.

use crate::edge::Rust;
pub use spanscope_core::config::{Config, ConfigError, OutputFormat};

/// Optional settings; specified values override environment variables.
pub type ConfigBuilder = spanscope_core::config::ConfigBuilder<Rust>;

/// Parses `--spanscope-*` flags and returns all unrecognized arguments unchanged.
///
/// Supported flags are `output`, `format`, `sample-rate`, `max-roots`,
/// `subtract-overhead`, `sampler-rate`, `auto-flush`, `overwrite`, `program`, `version`, and `git-sha`. Values may
/// follow `=` or the flag in the next argument. `--` ends profiler parsing.
pub fn init_from_args<I, S>(args: I) -> Result<Vec<String>, ConfigError>
where
    I: IntoIterator<Item = S>,
    S: Into<String>,
{
    spanscope_core::config::init_from_args::<Rust, I, S>(args)
}
