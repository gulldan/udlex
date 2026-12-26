//! Shared primitives for reading path-addressed files without following the
//! final component or confusing a replaced directory entry with the opened
//! descriptor.

use std::fs::{File, Metadata, OpenOptions};
use std::io::{ErrorKind, Read};
use std::path::Path;

use memmap2::Mmap;
use sha2::{Digest as _, Sha256};

/// Why a path could not be opened as a regular file.
#[derive(Debug)]
pub enum OpenRegularError {
    /// A filesystem operation failed.
    Io(std::io::Error),
    /// The path or descriptor is a symlink, directory, or special file.
    NotRegular,
}

/// Why a descriptor no longer represents the stable path that was opened.
#[derive(Debug)]
pub enum StabilityError {
    /// A filesystem operation failed.
    Io(std::io::Error),
    /// Identity, modification time, or byte length changed.
    Changed,
}

/// Size and SHA-256 observed while streaming an opened descriptor.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Integrity {
    pub size: u64,
    pub sha256: String,
}

/// Why a regular file could not be authenticated and mapped.
#[derive(Debug)]
pub enum MapVerifiedError {
    Open(OpenRegularError),
    Read(std::io::Error),
    Changed,
    Mismatch(Integrity),
    Map(std::io::Error),
}

/// Whether an immutable generation identifier is one safe path component.
pub fn valid_generation_id(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 128
        && !matches!(value, "." | "..")
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
}

/// Creates a temporary file to rename into place, readable by everyone who may
/// read an ordinary new file; `tempfile` alone keeps it private to its owner.
#[cfg(any(feature = "train", feature = "user-dictionary-write"))]
pub fn temporary_in(directory: &Path) -> std::io::Result<tempfile::NamedTempFile> {
    let builder = &mut tempfile::Builder::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        builder.permissions(std::fs::Permissions::from_mode(0o666));
    }
    builder.tempfile_in(directory)
}

/// Deletes the staging directories that killed writers left behind. Only the
/// holder of the writer lock may ask for it: then nobody else is staging.
#[cfg(any(feature = "train", feature = "user-dictionary-write"))]
pub fn remove_abandoned_staging(generations: &Path) {
    let Ok(entries) = std::fs::read_dir(generations) else {
        return;
    };
    for path in entries.flatten().map(|entry| entry.path()) {
        let staged = path
            .file_name()
            .is_some_and(|name| name.as_encoded_bytes().starts_with(b".building-"));
        if staged {
            // Renamed first: on a mount whose locks do not reach other machines
            // the owner may be alive, and must fail, not publish what is left.
            let abandoned = path.with_extension("abandoned");
            let _ = std::fs::rename(&path, &abandoned);
            let _ = std::fs::remove_dir_all(&abandoned);
        }
    }
}

/// Adds the platform flag that opens the final path component itself.
pub fn no_follow(options: &mut OpenOptions) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt as _;
        options.custom_flags(libc::O_NOFOLLOW);
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt as _;
        const FILE_FLAG_OPEN_REPARSE_POINT: u32 = 0x0020_0000;
        options.custom_flags(FILE_FLAG_OPEN_REPARSE_POINT);
    }
    #[cfg(not(any(unix, windows)))]
    let _ = options;
}

/// Opens a regular file without following a symlink.
///
/// Another file may be renamed over the path meanwhile, which is how `current`
/// moves: the one that was opened is complete either way.
pub fn open_regular(path: &Path) -> Result<(File, Metadata), OpenRegularError> {
    let path_metadata = std::fs::symlink_metadata(path).map_err(OpenRegularError::Io)?;
    if path_metadata.file_type().is_symlink() || !path_metadata.is_file() {
        return Err(OpenRegularError::NotRegular);
    }
    let mut options = OpenOptions::new();
    options.read(true);
    no_follow(&mut options);
    let file = options.open(path).map_err(OpenRegularError::Io)?;
    let descriptor_metadata = file.metadata().map_err(OpenRegularError::Io)?;
    if !descriptor_metadata.is_file() {
        return Err(OpenRegularError::NotRegular);
    }
    Ok((file, descriptor_metadata))
}

/// Checks that a descriptor and its path still name the bytes just consumed.
pub fn verify_stable(
    path: &Path,
    before: &Metadata,
    file: &File,
    observed_size: u64,
) -> Result<(), StabilityError> {
    let descriptor_after = file.metadata().map_err(StabilityError::Io)?;
    let path_after = std::fs::symlink_metadata(path).map_err(StabilityError::Io)?;
    if path_after.file_type().is_symlink()
        || !path_after.is_file()
        || !unchanged(before, &descriptor_after)
        || !same_file(&descriptor_after, &path_after)
        || descriptor_after.len() != observed_size
    {
        return Err(StabilityError::Changed);
    }
    Ok(())
}

/// Streams one stable regular file through SHA-256.
#[cfg(any(feature = "train", feature = "user-dictionary-write"))]
pub fn file_integrity(path: &Path) -> Result<Integrity, MapVerifiedError> {
    let (file, before) = open_regular(path).map_err(MapVerifiedError::Open)?;
    let observed = Hashed::new(&file).finish()?;
    verify_stable(path, &before, &file, observed.size).map_err(|error| match error {
        StabilityError::Io(source) => MapVerifiedError::Read(source),
        StabilityError::Changed => MapVerifiedError::Changed,
    })?;
    Ok(observed)
}

/// Authenticates and maps the same stable regular-file descriptor.
///
/// `check` gets the mapping, `None` for a zero-byte file, and the content on
/// its way through the digest; what it makes of them is returned only when the
/// digest is as expected.
pub fn map_verified<T>(
    path: &Path,
    expected: &Integrity,
    check: impl FnOnce(Option<Mmap>, &mut dyn Read) -> T,
) -> Result<T, MapVerifiedError> {
    let (file, before) = open_regular(path).map_err(MapVerifiedError::Open)?;
    let mapping = if before.len() == 0 {
        None
    } else {
        // SAFETY: nothing made of this mapping is returned before the full
        // contents and stable path of its descriptor are verified below.
        // Immutable published generations must not mutate the inode while a
        // reader holds the mapping.
        Some(unsafe { Mmap::map(&file) }.map_err(MapVerifiedError::Map)?)
    };
    let mut hashed = Hashed::new(&file);
    let checked = check(mapping, &mut hashed);
    let observed = hashed.finish()?;
    if &observed != expected {
        return Err(MapVerifiedError::Mismatch(observed));
    }
    verify_stable(path, &before, &file, observed.size).map_err(|error| match error {
        StabilityError::Io(source) => MapVerifiedError::Read(source),
        StabilityError::Changed => MapVerifiedError::Changed,
    })?;
    Ok(checked)
}

/// Reads up to `length` bytes and drops them.
pub fn pass(content: &mut dyn Read, length: usize) -> std::io::Result<()> {
    let mut content = content.take(length as u64);
    let mut buffer = vec![0_u8; length.min(128 * 1024)];
    loop {
        match content.read(&mut buffer) {
            Ok(0) => return Ok(()),
            Err(error) if error.kind() != ErrorKind::Interrupted => return Err(error),
            _ => {}
        }
    }
}

/// A file from its start, hashed as it is read.
struct Hashed<R> {
    file: R,
    digest: Sha256,
    size: u64,
    /// The code of a failed read: the read after it may succeed.
    failed: Option<i32>,
}

impl<R: Read> Hashed<R> {
    fn new(file: R) -> Self {
        Self {
            file,
            digest: Sha256::new(),
            size: 0,
            failed: None,
        }
    }

    /// Hashes what nobody has read yet.
    fn finish(mut self) -> Result<Integrity, MapVerifiedError> {
        pass(&mut self, usize::MAX).map_err(MapVerifiedError::Read)?;
        if let Some(code) = self.failed {
            return Err(MapVerifiedError::Read(std::io::Error::from_raw_os_error(
                code,
            )));
        }
        Ok(Integrity {
            size: self.size,
            sha256: hex_lower(&self.digest.finalize()),
        })
    }
}

impl<R: Read> Read for Hashed<R> {
    fn read(&mut self, buffer: &mut [u8]) -> std::io::Result<usize> {
        let read = self.file.read(buffer).inspect_err(|error| {
            if error.kind() != ErrorKind::Interrupted {
                self.failed = error.raw_os_error();
            }
        })?;
        self.digest.update(buffer.get(..read).unwrap_or_default());
        self.size = self.size.saturating_add(read as u64);
        Ok(read)
    }
}

#[cfg(unix)]
pub fn same_file(left: &Metadata, right: &Metadata) -> bool {
    use std::os::unix::fs::MetadataExt as _;

    (left.dev(), left.ino()) == (right.dev(), right.ino())
}

#[cfg(windows)]
pub fn same_file(left: &Metadata, right: &Metadata) -> bool {
    use std::os::windows::fs::MetadataExt as _;

    left.file_attributes() == right.file_attributes()
        && left.creation_time() == right.creation_time()
        && left.file_size() == right.file_size()
}

#[cfg(not(any(unix, windows)))]
pub fn same_file(left: &Metadata, right: &Metadata) -> bool {
    left.is_file() && right.is_file() && left.len() == right.len()
}

/// Whether nothing was written to a file. ctime does not tell: it also moves
/// when an installer makes one more hard link to the same bytes.
fn unchanged(left: &Metadata, right: &Metadata) -> bool {
    same_file(left, right)
        && left.len() == right.len()
        && left.modified().ok() == right.modified().ok()
}

/// Renames a finished temporary file over `path`.
///
/// While a reader has the old file open, Windows refuses the call that
/// `NamedTempFile::persist` makes, but not the one the standard library makes.
#[cfg(any(feature = "train", feature = "user-dictionary-write"))]
pub fn rename_over(temporary: tempfile::NamedTempFile, path: &Path) -> std::io::Result<()> {
    let (_, temporary) = temporary.keep()?;
    std::fs::rename(&temporary, path).inspect_err(|_| {
        let _ = std::fs::remove_file(&temporary);
    })
}

/// Flushes a file or directory. On macOS `sync_all` also empties the cache of the
/// disk; network shares refuse that, but take the plain call.
#[cfg(any(feature = "train", feature = "user-dictionary-write"))]
pub fn sync(file: &File) -> std::io::Result<()> {
    let synced = file.sync_all();
    #[cfg(target_vendor = "apple")]
    if let Err(error) = &synced
        && matches!(
            error.raw_os_error(),
            Some(libc::ENOTSUP | libc::ENOTTY | libc::EINVAL)
        )
    {
        use std::os::fd::AsRawFd as _;
        // SAFETY: `file` keeps the descriptor open.
        return match unsafe { libc::fsync(file.as_raw_fd()) } {
            0 => Ok(()),
            _ => Err(std::io::Error::last_os_error()),
        };
    }
    synced
}

/// Flushes the names in a directory where that is possible: off Unix std cannot
/// open one as a `File`, and shared folders of virtual machines answer `EINVAL`.
#[cfg(any(feature = "train", feature = "user-dictionary-write"))]
#[cfg_attr(
    not(unix),
    allow(
        clippy::missing_const_for_fn,
        clippy::unnecessary_wraps,
        reason = "only Unix has work here"
    )
)]
pub fn sync_directory(directory: &Path) -> std::io::Result<()> {
    #[cfg(unix)]
    match File::open(directory).and_then(|file| sync(&file)) {
        Err(error) if error.kind() == ErrorKind::InvalidInput => {}
        synced => return synced,
    }
    #[cfg(not(unix))]
    let _ = directory;
    Ok(())
}

/// The one writer of a directory, across processes.
///
/// A first build that failed unlinks the file, and two writers must not hold two
/// inodes: `open` compares the path with the descriptor under the lock.
#[cfg(any(feature = "train", feature = "user-dictionary-write"))]
#[derive(Debug)]
pub struct WriterLock(File);

#[cfg(any(feature = "train", feature = "user-dictionary-write"))]
impl WriterLock {
    /// Opens the lock file without following a symlink and locks it by `lock`.
    pub fn open(
        path: &Path,
        lock: impl FnOnce(&File) -> std::io::Result<()>,
    ) -> std::io::Result<Self> {
        use std::io::Write as _;

        let mut options = OpenOptions::new();
        options.create(true).read(true).write(true);
        no_follow(&mut options);
        let file = options.open(path)?;
        // Lock first: until then the holder may rewrite the file between the two
        // reads below, and on Windows its size is part of the identity.
        lock(&file)?;
        let mut held = Self(file);
        let named = std::fs::symlink_metadata(path)?;
        if !named.is_file() || !same_file(&named, &held.0.metadata()?) {
            return Err(std::io::Error::other(
                "writer lock must be one stable regular file",
            ));
        }
        held.0.set_len(0)?;
        writeln!(held.0, "{}", std::process::id())?;
        Ok(held)
    }
}

#[cfg(any(feature = "train", feature = "user-dictionary-write"))]
impl Drop for WriterLock {
    /// A child forked meanwhile shares the lock, so closing our copy of the
    /// descriptor would leave it with the child.
    fn drop(&mut self) {
        let _ = self.0.unlock();
    }
}

/// Lower-case hex of a digest; `sha2` 0.11 output has no `LowerHex`.
pub fn hex_lower(bytes: &[u8]) -> String {
    use std::fmt::Write as _;
    bytes.iter().fold(
        String::with_capacity(bytes.len().saturating_mul(2)),
        |mut out, byte| {
            let _ = write!(out, "{byte:02x}");
            out
        },
    )
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::{ErrorKind, Hashed, MapVerifiedError, Read, valid_generation_id};

    /// `/proc` refuses it as the shared folders of virtual machines do.
    #[cfg(all(
        target_os = "linux",
        any(feature = "train", feature = "user-dictionary-write")
    ))]
    #[test]
    fn a_directory_that_cannot_be_flushed_is_no_failure() {
        super::sync_directory(std::path::Path::new("/proc")).unwrap();
        super::sync_directory(std::path::Path::new("/missing")).unwrap_err();
    }

    /// A network mount may break off a read when a signal arrives.
    #[test]
    fn an_interrupted_read_is_repeated() {
        struct Interrupted<'a>(bool, &'a [u8]);

        impl Read for Interrupted<'_> {
            fn read(&mut self, buffer: &mut [u8]) -> std::io::Result<usize> {
                self.0 = !self.0;
                if self.0 {
                    return Err(ErrorKind::Interrupted.into());
                }
                self.1.read(buffer)
            }
        }

        assert_eq!(
            Hashed::new(Interrupted(false, b"table")).finish().unwrap(),
            Hashed::new(b"table".as_slice()).finish().unwrap()
        );
    }

    /// The check of a table calls it malformed after any error.
    #[test]
    fn a_failed_read_is_told_even_when_the_next_one_succeeds() {
        struct Failing<'a>(bool, &'a [u8]);

        impl Read for Failing<'_> {
            fn read(&mut self, buffer: &mut [u8]) -> std::io::Result<usize> {
                if std::mem::take(&mut self.0) {
                    return Err(std::io::Error::from_raw_os_error(5));
                }
                self.1.read(buffer)
            }
        }

        let mut hashed = Hashed::new(Failing(true, b"table"));
        assert!(hashed.read(&mut [0; 2]).is_err());
        assert!(matches!(
            hashed.finish(),
            Err(MapVerifiedError::Read(error)) if error.raw_os_error() == Some(5)
        ));
    }

    #[cfg(all(unix, any(feature = "train", feature = "user-dictionary-write")))]
    #[test]
    fn a_new_hard_link_is_not_a_change_and_a_write_is() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("table");
        std::fs::write(&path, b"table").unwrap();
        let (file, before) = super::open_regular(&path).unwrap();
        // Longer than one tick of the clock that stamps files.
        std::thread::sleep(std::time::Duration::from_millis(20));
        std::fs::hard_link(&path, directory.path().join("link")).unwrap();
        assert!(super::verify_stable(&path, &before, &file, 5).is_ok());
        std::fs::write(&path, b"TABLE").unwrap();
        assert!(super::verify_stable(&path, &before, &file, 5).is_err());
    }

    #[cfg(any(feature = "train", feature = "user-dictionary-write"))]
    mod writer_lock {
        use std::fs::File;

        use crate::secure_fs::WriterLock;

        #[test]
        fn waiting_writers_accept_a_lock_file_its_holder_rewrites() {
            let temporary = tempfile::tempdir().unwrap();
            let path = temporary.path().join("lock");
            std::thread::scope(|scope| {
                for _ in 0..4 {
                    scope.spawn(|| {
                        for _ in 0..50 {
                            WriterLock::open(&path, File::lock).unwrap();
                        }
                    });
                }
            });
        }

        #[cfg(unix)]
        #[test]
        fn a_waiting_writer_refuses_a_lock_file_replaced_meanwhile() {
            let temporary = tempfile::tempdir().unwrap();
            let path = temporary.path().join("lock");
            let holder = WriterLock::open(&path, File::lock).unwrap();
            let waited = std::thread::scope(|scope| {
                let waiting = scope.spawn(|| WriterLock::open(&path, File::lock));
                std::thread::sleep(std::time::Duration::from_millis(100));
                std::fs::remove_file(&path).unwrap();
                std::fs::write(&path, "").unwrap();
                drop(holder);
                waiting.join().unwrap()
            });
            // A writer that came late may hold the lock, but only the one at the path.
            assert!(waited.map_or(true, |lock| crate::secure_fs::same_file(
                &lock.0.metadata().unwrap(),
                &std::fs::metadata(&path).unwrap()
            )));
        }

        #[test]
        fn a_copy_of_the_descriptor_does_not_keep_the_lock() {
            let temporary = tempfile::tempdir().unwrap();
            let path = temporary.path().join("lock");
            let lock = WriterLock::open(&path, File::lock).unwrap();
            // What a child forked at this moment holds.
            let _inherited = lock.0.try_clone().unwrap();
            drop(lock);
            WriterLock::open(&path, |file| Ok(file.try_lock()?)).unwrap();
        }
    }

    #[cfg(all(unix, any(feature = "train", feature = "user-dictionary-write")))]
    #[test]
    fn a_pointer_replaced_by_rename_opens_at_any_moment() {
        use std::sync::atomic::{AtomicBool, Ordering::Relaxed};

        let directory = tempfile::tempdir().unwrap();
        let [current, next] = ["current", "next"].map(|name| directory.path().join(name));
        std::fs::write(&current, "one").unwrap();
        let done = AtomicBool::new(false);
        let failed = std::thread::scope(|scope| {
            scope.spawn(|| {
                while !done.load(Relaxed) {
                    std::fs::write(&next, "two").unwrap();
                    std::fs::rename(&next, &current).unwrap();
                }
            });
            let failed = (0..5000).find_map(|_| super::open_regular(&current).err());
            done.store(true, Relaxed);
            failed
        });
        assert!(failed.is_none(), "{failed:?}");
    }

    #[cfg(any(feature = "train", feature = "user-dictionary-write"))]
    #[test]
    fn a_file_is_replaced_while_a_reader_has_it_open() {
        use std::io::Write as _;

        let directory = tempfile::tempdir().unwrap();
        let current = directory.path().join("current");
        std::fs::write(&current, "old").unwrap();
        let _reader = super::open_regular(&current).unwrap();
        let mut temporary = tempfile::NamedTempFile::new_in(&directory).unwrap();
        temporary.write_all(b"new").unwrap();
        super::rename_over(temporary, &current).unwrap();
        assert_eq!(std::fs::read(&current).unwrap(), b"new");
    }

    #[cfg(any(feature = "train", feature = "user-dictionary-write"))]
    #[test]
    fn a_refused_rename_leaves_no_temporary_file() {
        let directory = tempfile::tempdir().unwrap();
        let taken = directory.path().join("taken");
        std::fs::create_dir(&taken).unwrap();
        let temporary = tempfile::NamedTempFile::new_in(&directory).unwrap();
        assert!(super::rename_over(temporary, &taken).is_err());
        assert_eq!(std::fs::read_dir(&directory).unwrap().count(), 1);
    }

    #[test]
    fn generation_ids_are_single_bounded_components() {
        assert!(valid_generation_id("sha256_0123-ABCD"));
        for invalid in ["", ".", "..", "with/slash", "with space", "é"] {
            assert!(!valid_generation_id(invalid), "{invalid:?}");
        }
        assert!(!valid_generation_id(&"a".repeat(129)));
    }
}
