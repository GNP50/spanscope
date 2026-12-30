//! The files of a delivery, under names with `/` whatever the system.
//!
//! An archive counts as a folder. Its files are read where they are: no name that an
//! archive gives ever becomes a path on the disk.

use super::archive::{self, Archive, Entry};
use std::cell::Cell;
use std::collections::btree_map::{self, BTreeMap};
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

/// What an archive, which anyone could have made, may ask of this program.
#[derive(Clone, Copy, Debug)]
pub(super) struct Limits {
    /// Archives inside each other.
    pub(super) nesting: usize,
    /// Folders inside each other in one archive.
    pub(super) folders: usize,
    /// Files and folders of all archives together.
    pub(super) entries: usize,
    /// Bytes that all archives together can decompress to.
    pub(super) bytes: u64,
}

impl Limits {
    pub(super) const DEFAULT: Self = Self {
        nesting: 4,
        folders: 32,
        entries: 100_000,
        bytes: 16 << 30,
    };
}

enum Location {
    Disk(PathBuf),
    /// Position of the archive, and the entry in it.
    Archived(usize, Entry),
}

/// Every file below one folder, by its path from there.
pub(super) struct Files {
    /// Name of what was given, for a project at the top without a name.
    pub(super) name: String,
    at: BTreeMap<String, Location>,
    archives: Vec<Archive>,
    limits: Limits,
    /// What is left of the limits.
    entries: usize,
    bytes: Cell<u64>,
}

/// Files that systems and archivers add on their own.
pub(super) fn is_clutter(name: &str) -> bool {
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

pub(super) fn is_archive(name: &str) -> bool {
    name.to_ascii_lowercase().ends_with(".zip")
}

/// The folder and the name of a file.
pub(super) fn split(path: &str) -> (&str, &str) {
    path.rsplit_once('/').unwrap_or(("", path))
}

impl Files {
    /// Finds the files of a folder or an archive. `skip` is where the report goes: an earlier one can
    /// hold copies of profiles.
    pub(super) fn open(
        input: &Path,
        skip: Option<&Path>,
        limits: Limits,
        issues: &mut Vec<Issue>,
    ) -> Result<Self, String> {
        let named = |error| format!("{}: {error}", input.display());
        // The folder itself can be a link; `.` has no name until it is resolved.
        let root = fs::canonicalize(input).map_err(named)?;
        let mut files = Self {
            name: root
                .file_name()
                .map_or_else(String::new, |name| name.to_string_lossy().into_owned()),
            at: BTreeMap::new(),
            archives: Vec::new(),
            limits,
            entries: limits.entries,
            bytes: Cell::new(limits.bytes),
        };
        if !root.is_dir() {
            let file = fs::File::open(&root).map_err(named)?;
            files
                .add_archive("", file, issues)
                .map_err(|error| format!("{}: {error}", input.display()))?;
        } else {
            let skip = skip.and_then(|path| fs::canonicalize(path).ok());
            files.walk(&root, skip.as_deref(), issues)?;
        }
        files.expand(issues);
        Ok(files)
    }

    /// Lists an archive as the folder `name`.
    fn add_archive(
        &mut self,
        name: &str,
        file: fs::File,
        issues: &mut Vec<Issue>,
    ) -> Result<(), String> {
        let (archive, entries) = archive::open(file, self.limits.folders, &mut self.entries)?;
        for (path, entry) in entries {
            let path = join(name, &path);
            match entry {
                Ok(entry) => match self.at.entry(path) {
                    btree_map::Entry::Vacant(vacant) => {
                        vacant.insert(Location::Archived(self.archives.len(), entry));
                    }
                    btree_map::Entry::Occupied(taken) => issues.push(Issue::new(
                        taken.key(),
                        "several files of the archive have this name; the first is used",
                    )),
                },
                Err(problem) => issues.push(Issue::new(path, problem)),
            }
        }
        self.archives.push(archive);
        Ok(())
    }

    /// Replaces every archive with its files, and those that are archives in turn.
    fn expand(&mut self, issues: &mut Vec<Issue>) {
        let mut found = self
            .paths()
            .filter(|path| is_archive(path))
            .map(|path| (path.to_owned(), 1))
            .collect::<Vec<_>>();
        while let Some((name, nesting)) = found.pop() {
            let Some(location) = self.at.remove(&name) else {
                continue;
            };
            let opened = if nesting > self.limits.nesting {
                Err(format!(
                    "more than {} archives inside each other",
                    self.limits.nesting
                ))
            } else {
                match &location {
                    Location::Disk(path) => fs::File::open(path).map_err(|error| error.to_string()),
                    Location::Archived(archive, entry) => {
                        self.archives[*archive].unpack(entry, &self.bytes)
                    }
                }
            };
            if let Err(problem) = opened.and_then(|file| self.add_archive(&name, file, issues)) {
                issues.push(Issue::new(name, problem));
                continue;
            }
            let inside = format!("{name}/");
            found.extend(
                self.paths()
                    .filter(|path| path.starts_with(&inside) && is_archive(path))
                    .map(|path| (path.to_owned(), nesting + 1)),
            );
        }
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
                        self.at.insert(name, Location::Disk(path));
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

    /// The files that are not in an archive.
    pub(super) fn on_disk(&self) -> impl Iterator<Item = &Path> {
        self.at.values().filter_map(|location| match location {
            Location::Disk(path) => Some(path.as_path()),
            Location::Archived(..) => None,
        })
    }

    /// Reads a file of at most `limit` bytes.
    pub(super) fn read(&self, path: &str, limit: u64) -> Result<Vec<u8>, String> {
        match self.at.get(path).ok_or("there is no such file")? {
            Location::Disk(path) => {
                let file = fs::File::open(path).map_err(|error| error.to_string())?;
                read_limited(file, limit)
            }
            Location::Archived(archive, entry) => {
                self.archives[*archive].read(entry, limit, &self.bytes)
            }
        }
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
