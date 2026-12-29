//! Optional host-side HTML report built from the same checked-in viewer asset.

use crate::config::{Config, OutputFormat};
use crate::export::{destination, write_atomically, Destination, ExportError};
use flate2::read::GzDecoder;
use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::Command;

const TEMPLATE: &str = include_str!("../assets/viewer.html");
const INLINE_LIMIT: usize = 50 * 1024 * 1024;

/// Present in every report made from the template and in no profile.
const REPORT_MARKER: &str = "<script id=\"spanscope-bootstrap\"";

/// `profile.json` becomes `profile.report.html`, never the profile's own path.
fn report_path(profile: &Path) -> PathBuf {
    let path = profile.with_extension("report.html");
    if path != profile {
        return path;
    }
    let mut name = profile.file_name().unwrap_or_default().to_owned();
    name.push(".report.html");
    profile.with_file_name(name)
}

fn invalid_input(message: String) -> ExportError {
    ExportError::Io(std::io::Error::new(
        std::io::ErrorKind::InvalidInput,
        message,
    ))
}

fn emit_viewer(
    profile: &Path,
    format: OutputFormat,
    overwrite: bool,
) -> Result<PathBuf, ExportError> {
    if format == OutputFormat::Text {
        return Err(invalid_input(
            "viewer emission needs JSON or gzip output".into(),
        ));
    }
    if matches!(destination(profile)?, Destination::Stream) {
        return Err(invalid_input(
            "viewer emission needs a regular output file".into(),
        ));
    }
    let path = report_path(profile);
    match fs::read(&path) {
        Ok(existing) => {
            let is_report = existing
                .windows(REPORT_MARKER.len())
                .any(|window| window == REPORT_MARKER.as_bytes());
            if !overwrite || !is_report {
                return Err(invalid_input(format!(
                    "{} already exists and was kept",
                    path.display()
                )));
            }
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => return Err(error.into()),
    }
    let bytes = fs::read(profile)?;
    let decoded = if format == OutputFormat::Gzip {
        let mut data = Vec::new();
        GzDecoder::new(bytes.as_slice()).read_to_end(&mut data)?;
        data
    } else {
        bytes
    };
    let (bootstrap, extra) = if decoded.len() <= INLINE_LIMIT {
        let source = std::str::from_utf8(&decoded).map_err(|error| {
            ExportError::Io(std::io::Error::new(std::io::ErrorKind::InvalidData, error))
        })?;
        let escaped = source
            .replace('&', "\\u0026")
            .replace('<', "\\u003c")
            .replace('>', "\\u003e")
            .replace('\u{2028}', "\\u2028")
            .replace('\u{2029}', "\\u2029");
        (
            "{\"mode\":\"inline\"}".to_owned(),
            format!(
                "<script id=\"spanscope-profile\" type=\"application/json\">{escaped}</script>"
            ),
        )
    } else {
        let suggested = profile.file_name().unwrap_or_default().to_string_lossy();
        (
            serde_json::json!({"mode":"picker", "suggested": suggested}).to_string(),
            String::new(),
        )
    };
    let safe_bootstrap = bootstrap
        .replace('&', "\\u0026")
        .replace('<', "\\u003c")
        .replace('>', "\\u003e");
    let html = TEMPLATE
        .replace("__SPANSCOPE_BOOTSTRAP__", &safe_bootstrap)
        .replace("</body>", &format!("{extra}\n</body>"));
    write_atomically(&path, overwrite, |mut file| {
        Ok(file.write_all(html.as_bytes())?)
    })?;
    Ok(path)
}

/// Makes the report of the profile just written and opens it.
pub fn open_report(profile: &Path, config: &Config) {
    match emit_viewer(profile, config.format, config.overwrite) {
        Ok(report) => open_browser(&report),
        Err(error) => eprintln!("spanscope: could not create viewer: {error}"),
    }
}

fn open_browser(path: &Path) {
    let status = {
        #[cfg(target_os = "linux")]
        {
            Command::new("xdg-open").arg(path).status()
        }
        #[cfg(target_os = "macos")]
        {
            Command::new("open").arg(path).status()
        }
        #[cfg(target_os = "windows")]
        {
            Command::new("explorer").arg(path).status()
        }
        #[cfg(not(any(target_os = "linux", target_os = "macos", target_os = "windows")))]
        {
            Err(std::io::Error::new(
                std::io::ErrorKind::Unsupported,
                "automatic browser opening is unsupported",
            ))
        }
    };
    match status {
        Ok(status) if status.success() => {}
        Ok(status) => eprintln!(
            "spanscope: browser opener exited with {status}; report at {}",
            path.display()
        ),
        Err(error) => eprintln!(
            "spanscope: could not open report: {error}; report at {}",
            path.display()
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn emitted_html_escapes_profile_script_terminators() {
        let input =
            std::env::temp_dir().join(format!("spanscope-viewer-{}.json", std::process::id()));
        fs::write(
            &input,
            br#"{"name":"</script><script>window.pwned=true</script>"}"#,
        )
        .unwrap();
        let output = emit_viewer(&input, OutputFormat::Json, true).unwrap();
        let html = fs::read_to_string(&output).unwrap();
        assert!(html.contains("\\u003c/script\\u003e\\u003cscript\\u003ewindow.pwned"));
        assert!(!html.contains("</script><script>window.pwned"));
        fs::remove_file(input).unwrap();
        fs::remove_file(output).unwrap();
    }

    #[test]
    fn report_never_replaces_the_profile_or_a_foreign_file() {
        let dir = std::env::temp_dir().join(format!("spanscope-report-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let contents = r#"{"schema_version":1}"#;

        for name in ["trace.html", "trace.report.html", "trace"] {
            let profile = dir.join(name);
            fs::write(&profile, contents).unwrap();
            let report = emit_viewer(&profile, OutputFormat::Json, true).unwrap();
            assert_ne!(report, profile);
            assert_eq!(fs::read_to_string(&profile).unwrap(), contents);
            fs::remove_file(report).unwrap();
            fs::remove_file(profile).unwrap();
        }

        let profile = dir.join("run.json");
        fs::write(&profile, contents).unwrap();
        let foreign = dir.join("run.report.html");
        fs::write(&foreign, "<p>mine</p>").unwrap();
        assert!(emit_viewer(&profile, OutputFormat::Json, true).is_err());
        assert_eq!(fs::read_to_string(&foreign).unwrap(), "<p>mine</p>");

        fs::remove_file(&foreign).unwrap();
        let first = emit_viewer(&profile, OutputFormat::Json, false).unwrap();
        assert!(emit_viewer(&profile, OutputFormat::Json, false).is_err());
        assert_eq!(
            emit_viewer(&profile, OutputFormat::Json, true).unwrap(),
            first
        );
        fs::remove_dir_all(dir).unwrap();
    }
}
