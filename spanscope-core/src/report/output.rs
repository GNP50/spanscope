//! Report files: planned before anything is written, so no input is ever lost.

use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};

/// The file a path leads to, even when the file does not exist yet.
fn resolve(path: &Path) -> PathBuf {
    if let Ok(resolved) = fs::canonicalize(path) {
        return resolved;
    }
    let parent = path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    // Report directories can still be missing here, so walk up to one that exists.
    let parent = if parent == path {
        parent.to_path_buf()
    } else {
        match fs::canonicalize(parent) {
            Ok(parent) => parent,
            Err(_) if parent.parent().is_some() => resolve(parent),
            Err(_) => parent.to_path_buf(),
        }
    };
    match path.file_name() {
        Some(name) => parent.join(name),
        None => parent,
    }
}

/// Destinations of one run, checked against its inputs and each other.
pub(super) struct Plan {
    inputs: Vec<PathBuf>,
    outputs: Vec<PathBuf>,
    copied: Vec<String>,
}

impl Plan {
    pub(super) fn new<'a>(inputs: impl IntoIterator<Item = &'a Path>) -> Self {
        Self {
            inputs: inputs.into_iter().map(resolve).collect(),
            outputs: Vec::new(),
            copied: Vec::new(),
        }
    }

    /// Reserves a path that will be written.
    pub(super) fn output(&mut self, path: &Path) -> Result<(), String> {
        let resolved = resolve(path);
        if self.inputs.contains(&resolved) {
            return Err(format!(
                "{} is an input profile and would be overwritten; choose another output",
                path.display()
            ));
        }
        // Devices such as /dev/stdout can take several outputs.
        let replaceable = fs::metadata(path).map_or(true, |metadata| metadata.is_file());
        if replaceable && self.outputs.contains(&resolved) {
            return Err(format!("{} is the target of two outputs", path.display()));
        }
        self.outputs.push(resolved);
        Ok(())
    }

    /// Reserves the report page, which may replace only an earlier report.
    pub(super) fn report(&mut self, path: &Path) -> Result<(), String> {
        self.page(path, super::page::MARKER, "a spanscope report")
    }

    /// Reserves the page of many projects, which may replace only an earlier one.
    #[cfg(feature = "catalog")]
    pub(super) fn catalog(&mut self, path: &Path) -> Result<(), String> {
        self.page(path, super::page::CATALOG_MARKER, "a spanscope catalog")
    }

    fn page(&mut self, path: &Path, marker: &str, kind: &str) -> Result<(), String> {
        self.output(path)?;
        if path.exists() && read_page(path, marker).is_none() {
            return Err(format!(
                "{} is not {kind} and would be overwritten; choose another --output",
                path.display()
            ));
        }
        Ok(())
    }

    /// Reserves a profile copied beside the report. Returns whether it must be
    /// written: a file that already holds these bytes is left alone.
    pub(super) fn sidecar(
        &mut self,
        report: &Path,
        path: &Path,
        bytes: &[u8],
    ) -> Result<bool, String> {
        let name = path.file_name().unwrap_or_default().to_string_lossy();
        let copied = read_page(report, super::page::MARKER).is_some_and(|bootstrap| {
            bootstrap["copied"]
                .as_array()
                .is_some_and(|copied| copied.iter().any(|copy| copy.as_str() == Some(&*name)))
        });
        let current = fs::read(path).is_ok_and(|existing| existing == bytes);
        if current {
            self.outputs.push(resolve(path));
        } else {
            self.output(path)?;
            if path.exists() && !copied {
                return Err(format!(
                    "{} was not written by this report and would be overwritten; choose another --output",
                    path.display()
                ));
            }
        }
        // An original that already sits here is not a copy a later run may replace.
        if copied || !current {
            self.copied.push(name.into_owned());
        }
        Ok(!current)
    }

    /// Names of the profiles this report copied, recorded in the page itself.
    pub(super) fn copied(&self) -> &[String] {
        &self.copied
    }
}

/// The object in the marked element of an existing page, or `None` for any other file.
fn read_page(path: &Path, marker: &str) -> Option<serde_json::Value> {
    let html = String::from_utf8(fs::read(path).ok()?).ok()?;
    let (_, script) = html.split_once(marker)?;
    let (_, json) = script.split_once('>')?;
    let (json, _) = json.split_once("</script>")?;
    serde_json::from_str(json).ok()
}

/// Replaces a file in one step. Links, devices, and pipes are written through.
pub(super) fn write(path: &Path, bytes: &[u8]) -> io::Result<()> {
    if fs::symlink_metadata(path).is_ok_and(|metadata| !metadata.is_file()) {
        return fs::write(path, bytes);
    }
    let mut name = std::ffi::OsString::from(".");
    name.push(path.file_name().unwrap_or_default());
    name.push(format!(".{}.tmp", std::process::id()));
    let temporary = path.with_file_name(name);
    let mut file = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&temporary)?;
    let result = file
        .write_all(bytes)
        .and_then(|()| file.sync_all())
        .and_then(|()| {
            drop(file);
            fs::rename(&temporary, path)
        });
    if result.is_err() {
        let _ = fs::remove_file(&temporary);
    }
    result
}
