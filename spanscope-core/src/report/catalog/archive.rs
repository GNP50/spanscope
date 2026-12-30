//! Zip archives, which are untrusted input.
//!
//! Only names that stay inside the archive are listed, and nothing is unpacked under
//! them. What an entry says about its size is never believed: bytes are counted as they
//! come out.

use super::files::{is_clutter, read_limited};
use flate2::read::DeflateDecoder;
use rawzip::{
    CompressionMethod, FileReader, ZipArchive, ZipArchiveEntryWayfinder, RECOMMENDED_BUFFER_SIZE,
};
use std::cell::Cell;
use std::fs;
use std::io::{self, Read, Seek, Write};
use std::sync::atomic::{AtomicU64, Ordering};

pub(super) struct Archive(ZipArchive<FileReader>);

/// Where the bytes of a file are.
#[derive(Clone, Copy)]
pub(super) struct Entry {
    at: ZipArchiveEntryWayfinder,
    deflated: bool,
}

/// Paths of the files of an archive, or why one cannot be used.
type Listing = Vec<(String, Result<Entry, &'static str>)>;

/// The path of an entry without empty parts, `None` for clutter of the system.
fn clean(name: &str, folders: usize) -> Result<Option<String>, &'static str> {
    // Some archivers of Windows write its separators.
    let name = name.replace('\\', "/");
    if name.starts_with('/') || name.as_bytes().get(1) == Some(&b':') {
        return Err("refused: the archive gives an absolute path");
    }
    if name.contains('\0') {
        return Err("refused: the name is not valid");
    }
    let parts = name
        .split('/')
        .filter(|part| !matches!(*part, "" | "."))
        .collect::<Vec<_>>();
    if parts.contains(&"..") {
        return Err("refused: the path leaves the archive");
    }
    if parts.iter().any(|part| is_clutter(part)) {
        return Ok(None);
    }
    if parts.len() > folders {
        return Err("refused: too many folders inside each other");
    }
    Ok(Some(parts.join("/")))
}

/// Lists an archive. `left` is how many more entries can be listed in all.
pub(super) fn open(
    file: fs::File,
    folders: usize,
    left: &mut usize,
) -> Result<(Archive, Listing), String> {
    let error = |error: rawzip::Error| format!("not a readable zip archive: {error}");
    let mut buffer = vec![0; RECOMMENDED_BUFFER_SIZE];
    let archive = ZipArchive::from_file(file, &mut buffer).map_err(error)?;
    let mut listing = Vec::new();
    let mut entries = archive.entries(&mut buffer);
    while let Some(entry) = entries.next_entry().map_err(error)? {
        *left = left
            .checked_sub(1)
            .ok_or("refused: the archives hold too many files")?;
        let raw = entry.file_path();
        let name = String::from_utf8_lossy(raw.as_ref()).into_owned();
        let path = match clean(&name, folders) {
            Ok(Some(path)) => path,
            Ok(None) => continue,
            Err(problem) => {
                listing.push((name, Err(problem)));
                continue;
            }
        };
        if entry.mode().is_symlink() {
            listing.push((path, Err("refused: the archive holds a link")));
            continue;
        }
        if entry.is_dir() {
            continue;
        }
        let deflated = match entry.compression_method() {
            _ if entry.flags().is_encrypted() => Err("the archive is encrypted"),
            CompressionMethod::STORE => Ok(false),
            CompressionMethod::DEFLATE => Ok(true),
            _ => Err("compressed with a method that is not supported; use deflate"),
        };
        let at = entry.wayfinder();
        listing.push((path, deflated.map(|deflated| Entry { at, deflated })));
    }
    Ok((Archive(archive), listing))
}

/// Counts the bytes that archives decompress to.
struct Counted<'a, R> {
    source: R,
    left: &'a Cell<u64>,
}

impl<R: Read> Read for Counted<'_, R> {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        let read = self.source.read(buffer)?;
        let left = self.left.get().checked_sub(read as u64).ok_or_else(|| {
            io::Error::other("refused: the archives decompress to more than the limit")
        })?;
        self.left.set(left);
        Ok(read)
    }
}

impl Archive {
    /// The bytes of a file; an error at the end when they are not the ones that went in.
    fn reader<'a>(&'a self, entry: &Entry, left: &'a Cell<u64>) -> Result<impl Read + 'a, String> {
        let found = self.0.get_entry(entry.at).map_err(|e| e.to_string())?;
        let source: Box<dyn Read + 'a> = if entry.deflated {
            Box::new(DeflateDecoder::new(found.reader()))
        } else {
            Box::new(found.reader())
        };
        Ok(found.verifying_reader(Counted { source, left }))
    }

    pub(super) fn read(
        &self,
        entry: &Entry,
        limit: u64,
        left: &Cell<u64>,
    ) -> Result<Vec<u8>, String> {
        read_limited(self.reader(entry, left)?, limit)
    }

    /// Copies an archive inside this one to a file without a name.
    pub(super) fn unpack(&self, entry: &Entry, left: &Cell<u64>) -> Result<fs::File, String> {
        let mut source = self.reader(entry, left)?;
        let mut file = nameless().map_err(|error| error.to_string())?;
        io::copy(&mut source, &mut file)
            .and_then(|_| file.flush())
            .and_then(|()| file.rewind())
            .map_err(|error| error.to_string())?;
        Ok(file)
    }
}

/// A temporary file that is gone once it is closed, however the program ends.
fn nameless() -> io::Result<fs::File> {
    static SEQUENCE: AtomicU64 = AtomicU64::new(0);
    loop {
        let path = std::env::temp_dir().join(format!(
            "spanscope-{}-{}.zip",
            std::process::id(),
            SEQUENCE.fetch_add(1, Ordering::Relaxed)
        ));
        let mut options = fs::OpenOptions::new();
        options.read(true).write(true).create_new(true);
        #[cfg(unix)]
        std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
        match options.open(&path) {
            Ok(file) => {
                // The open file stays usable on every system.
                fs::remove_file(&path)?;
                return Ok(file);
            }
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
            Err(error) => return Err(error),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::files::{Files, Issue, Limits};
    use super::*;
    use rawzip::{path::EntryPath, ZipArchiveWriter};
    use std::path::PathBuf;

    fn zip(files: &[(&str, &[u8])]) -> Vec<u8> {
        let mut bytes = Vec::new();
        let mut archive = ZipArchiveWriter::new(&mut bytes);
        for (name, contents) in files {
            let (mut entry, config) = archive
                .new_file(EntryPath::verbatim(name.as_bytes()))
                .compression_method(CompressionMethod::DEFLATE)
                .start()
                .unwrap();
            let encoder = flate2::write::DeflateEncoder::new(&mut entry, Default::default());
            let mut writer = config.wrap(encoder);
            writer.write_all(contents).unwrap();
            let (encoder, descriptor) = writer.finish().unwrap();
            encoder.finish().unwrap();
            entry.finish(descriptor).unwrap();
        }
        archive.finish().unwrap();
        bytes
    }

    struct Saved(PathBuf);

    impl Saved {
        fn new(name: &str, bytes: &[u8]) -> Self {
            let name = format!("spanscope-archive-{}-{name}.zip", std::process::id());
            let path = std::env::temp_dir().join(name);
            fs::write(&path, bytes).unwrap();
            Self(path)
        }
    }

    impl Drop for Saved {
        fn drop(&mut self) {
            let _ = fs::remove_file(&self.0);
        }
    }

    fn list(name: &str, bytes: &[u8], limits: Limits) -> (Result<Files, String>, Vec<Issue>) {
        let saved = Saved::new(name, bytes);
        let mut issues = Vec::new();
        let files = Files::open(&saved.0, None, limits, &mut issues);
        (files, issues)
    }

    #[test]
    fn names_that_leave_the_archive_are_refused() {
        assert_eq!(clean("a//./b\\c", 3), Ok(Some("a/b/c".into())));
        assert_eq!(clean("__MACOSX/a/._b", 9), Ok(None));
        for name in [
            "/a",
            "\\a",
            "C:\\a",
            "c:a",
            "../a",
            "a/../../b",
            "a\\..\\b",
            "a\0b",
            "a/b/c/d",
        ] {
            assert!(clean(name, 3).is_err(), "{name:?}");
        }
    }

    #[test]
    fn archives_inside_archives_are_folders_up_to_a_depth() {
        let mut bytes = zip(&[("a.json", b"deep")]);
        for _ in 0..3 {
            bytes = zip(&[("in.zip", &bytes), ("b.json", b"b")]);
        }
        let (files, issues) = list("nested", &bytes, Limits::DEFAULT);
        let files = files.unwrap();
        assert_eq!(issues, []);
        assert_eq!(
            files.read("in.zip/in.zip/in.zip/a.json", 9).unwrap(),
            b"deep"
        );
        let limits = Limits {
            nesting: 2,
            ..Limits::DEFAULT
        };
        let (files, issues) = list("nested-limited", &bytes, limits);
        assert_eq!(files.unwrap().paths().count(), 3);
        assert_eq!(issues.len(), 1);
        assert!(issues[0].problem.contains("more than 2 archives"));
    }

    #[test]
    fn entries_and_bytes_are_limited() {
        let zeros = vec![0; 1 << 20];
        let bytes = zip(&[("a", &zeros), ("b", &zeros), ("c", b"")]);
        let limits = Limits {
            entries: 2,
            ..Limits::DEFAULT
        };
        let error = list("entries", &bytes, limits).0.err().unwrap();
        assert!(error.contains("too many files"), "{error}");
        let limits = Limits {
            bytes: 3 << 19,
            ..Limits::DEFAULT
        };
        let files = list("bytes", &bytes, limits).0.unwrap();
        assert!(files
            .read("a", 1 << 10)
            .unwrap_err()
            .contains("larger than"));
        let files = list("bytes", &bytes, limits).0.unwrap();
        assert_eq!(files.read("a", 1 << 20).unwrap(), zeros);
        assert!(files.read("b", 1 << 20).unwrap_err().contains("refused"));
        // An archive inside counts too, before anything of it is listed.
        let (files, issues) = list("bomb", &zip(&[("in.zip", &vec![0; 2 << 20])]), limits);
        assert_eq!(files.unwrap().paths().count(), 0);
        assert!(issues[0].problem.contains("refused"), "{issues:?}");
    }

    #[test]
    fn changed_bytes_are_noticed() {
        let mut bytes = Vec::new();
        let mut archive = ZipArchiveWriter::new(&mut bytes);
        let (mut entry, config) = archive.new_file("a").start().unwrap();
        let mut writer = config.wrap(&mut entry);
        writer.write_all(b"contents").unwrap();
        let (_, descriptor) = writer.finish().unwrap();
        entry.finish(descriptor).unwrap();
        archive.finish().unwrap();
        let at = bytes.windows(8).position(|at| at == b"contents").unwrap();
        bytes[at] = b'C';
        let files = list("changed", &bytes, Limits::DEFAULT).0.unwrap();
        assert!(files.read("a", 100).is_err());
    }
}
