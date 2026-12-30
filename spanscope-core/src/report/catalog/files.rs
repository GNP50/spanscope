//! The files of a delivery, under names with `/` whatever the system.

use std::collections::BTreeMap;
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};

/// Something that was left out, and where.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) struct Issue {
    pub(super) place: String,
    pub(super) problem: String,
}

impl Issue {
    pub(super) fn new(place: impl Into<String>, problem: impl Into<String>) -> Self {
        Self {
            place: place.into(),
            problem: problem.into(),
        }
    }
}

/// Every file below one folder, by its path from there.
pub(super) struct Files {
    /// Name of what was given, for a project at the top without a name.
    pub(super) name: String,
    at: BTreeMap<String, PathBuf>,
}

/// Files that systems and archivers add on their own.
fn is_clutter(name: &str) -> bool {
    name.starts_with('.') || name == "__MACOSX"
}

/// Joins a name to a folder, where the top folder is empty.
pub(super) fn join(folder: &str, name: &str) -> String {
    if folder.is_empty() {
        name.to_owned()
    } else {
        format!("{folder}/{name}")
    }
}

/// The folder and the name of a file.
pub(super) fn split(path: &str) -> (&str, &str) {
    path.rsplit_once('/').unwrap_or(("", path))
}

impl Files {
    /// Finds the files of a folder. `skip` is where the report goes: an earlier one can
    /// hold copies of profiles.
    pub(super) fn open(
        input: &Path,
        skip: Option<&Path>,
        issues: &mut Vec<Issue>,
    ) -> Result<Self, String> {
        let named = |error| format!("{}: {error}", input.display());
        // The folder itself can be a link; `.` has no name until it is resolved.
        let root = fs::canonicalize(input).map_err(named)?;
        if !root.is_dir() {
            return Err(format!("{} is not a folder", input.display()));
        }
        let mut files = Self {
            name: root
                .file_name()
                .map_or_else(String::new, |name| name.to_string_lossy().into_owned()),
            at: BTreeMap::new(),
        };
        let skip = skip.and_then(|path| fs::canonicalize(path).ok());
        files.walk(&root, skip.as_deref(), issues)?;
        Ok(files)
    }

    fn walk(
        &mut self,
        root: &Path,
        skip: Option<&Path>,
        issues: &mut Vec<Issue>,
    ) -> Result<(), String> {
        let mut folders = vec![(String::new(), root.to_path_buf())];
        while let Some((folder, path)) = folders.pop() {
            let entries = match fs::read_dir(&path) {
                Ok(entries) => entries,
                Err(error) if folder.is_empty() => {
                    return Err(format!("{}: {error}", path.display()))
                }
                Err(error) => {
                    issues.push(Issue::new(folder, error.to_string()));
                    continue;
                }
            };
            for entry in entries {
                let entry = match entry {
                    Ok(entry) => entry,
                    Err(error) => {
                        issues.push(Issue::new(&folder, error.to_string()));
                        continue;
                    }
                };
                let name = entry.file_name().to_string_lossy().into_owned();
                if is_clutter(&name) {
                    continue;
                }
                let (name, path) = (join(&folder, &name), entry.path());
                // Of the entry itself, not of what a link leads to.
                match entry.file_type() {
                    Ok(kind) if kind.is_dir() => {
                        if skip != Some(path.as_path()) {
                            folders.push((name, path));
                        }
                    }
                    Ok(kind) if kind.is_file() => {
                        self.at.insert(name, path);
                    }
                    // A link can lead outside or back to a folder above it.
                    Ok(kind) if kind.is_symlink() => {
                        issues.push(Issue::new(name, "links are not followed"));
                    }
                    Ok(_) => {}
                    Err(error) => issues.push(Issue::new(name, error.to_string())),
                }
            }
        }
        Ok(())
    }

    pub(super) fn paths(&self) -> impl Iterator<Item = &str> {
        self.at.keys().map(String::as_str)
    }

    pub(super) fn contains(&self, path: &str) -> bool {
        self.at.contains_key(path)
    }

    /// Reads a file of at most `limit` bytes.
    pub(super) fn read(&self, path: &str, limit: u64) -> Result<Vec<u8>, String> {
        let at = self.at.get(path).ok_or("there is no such file")?;
        let file = fs::File::open(at).map_err(|error| error.to_string())?;
        read_limited(file, limit)
    }
}

/// Reads to the end, or fails once there are more than `limit` bytes.
pub(super) fn read_limited(source: impl Read, limit: u64) -> Result<Vec<u8>, String> {
    let mut bytes = Vec::new();
    source
        .take(limit.saturating_add(1))
        .read_to_end(&mut bytes)
        .map_err(|error| error.to_string())?;
    if bytes.len() as u64 > limit {
        return Err(format!("larger than the limit of {}", size(limit)));
    }
    Ok(bytes)
}

fn size(bytes: u64) -> String {
    const MIB: u64 = 1024 * 1024;
    if bytes >= MIB {
        format!("{} MiB", bytes / MIB)
    } else {
        format!("{bytes} bytes")
    }
}
