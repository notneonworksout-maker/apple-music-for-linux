//! Runtime directory ownership, one daemon instance and owned socket cleanup.
use std::fs::{self, File, OpenOptions};
use std::io::{self, ErrorKind};
use std::os::unix::fs::{DirBuilderExt, FileTypeExt, MetadataExt, OpenOptionsExt, PermissionsExt};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};

fn uid() -> io::Result<u32> {
    Ok(fs::metadata("/proc/self")?.uid())
}

pub(crate) struct InstanceLock {
    _file: File,
}

impl InstanceLock {
    pub(crate) fn acquire(dir: &Path) -> io::Result<Self> {
        let owner = uid()?;
        fs::DirBuilder::new().recursive(true).mode(0o700).create(dir)?;
        let meta = fs::symlink_metadata(dir)?;
        if !meta.file_type().is_dir() || meta.uid() != owner {
            return Err(io::Error::new(ErrorKind::PermissionDenied, "Runtime directory is not an owned real directory"));
        }
        // Only our own directory; never change another user's path or symlink.
        fs::set_permissions(dir, fs::Permissions::from_mode(0o700))?;
        let path = dir.join("instance.lock");
        match fs::symlink_metadata(&path) {
            Ok(m) if !m.file_type().is_file() || m.uid() != owner => {
                return Err(io::Error::new(ErrorKind::PermissionDenied, "Unsafe instance lock path"));
            }
            Ok(_) => {}
            Err(e) if e.kind() == ErrorKind::NotFound => {}
            Err(e) => return Err(e),
        }
        let file = OpenOptions::new().read(true).write(true).create(true)
            .truncate(false).mode(0o600).open(&path)?;
        let actual = file.metadata()?;
        let visible = fs::symlink_metadata(&path)?;
        if !actual.file_type().is_file() || actual.uid() != owner ||
            visible.ino() != actual.ino() || visible.dev() != actual.dev() {
            return Err(io::Error::new(ErrorKind::PermissionDenied, "Instance lock identity changed"));
        }
        file.try_lock().map_err(|e| io::Error::new(ErrorKind::AlreadyExists,
            format!("Another Apple Music daemon owns the runtime directory: {e}")))?;
        Ok(Self { _file: file })
    }
}

pub(crate) struct SocketLease {
    path: PathBuf,
    dev: u64,
    ino: u64,
}

impl SocketLease {
    pub(crate) fn bind(path: &Path) -> io::Result<(UnixListener, Self)> {
        let owner = uid()?;
        match fs::symlink_metadata(path) {
            Ok(m) => {
                if !m.file_type().is_socket() || m.uid() != owner {
                    return Err(io::Error::new(ErrorKind::PermissionDenied, "Refusing to replace non-owned socket path"));
                }
                // An older installation may not hold our new lock. Never
                // remove a still-listening socket just because the lock is free.
                match UnixStream::connect(path) {
                    Ok(_) => return Err(io::Error::new(ErrorKind::AddrInUse, "Existing daemon socket is listening")),
                    Err(e) if e.kind() == ErrorKind::ConnectionRefused => {}
                    Err(e) => return Err(e),
                }
                let current = fs::symlink_metadata(path)?;
                if current.dev() != m.dev() || current.ino() != m.ino() {
                    return Err(io::Error::new(ErrorKind::AddrInUse, "Socket identity changed"));
                }
                fs::remove_file(path)?;
            }
            Err(e) if e.kind() == ErrorKind::NotFound => {}
            Err(e) => return Err(e),
        }
        let listener = UnixListener::bind(path)?;
        let meta = fs::symlink_metadata(path)?;
        let lease = Self { path: path.to_path_buf(), dev: meta.dev(), ino: meta.ino() };
        fs::set_permissions(path, fs::Permissions::from_mode(0o600))?;
        listener.set_nonblocking(true)?;
        Ok((listener, lease))
    }
}

impl Drop for SocketLease {
    fn drop(&mut self) {
        if let Ok(meta) = fs::symlink_metadata(&self.path) {
            if meta.file_type().is_socket() && meta.dev() == self.dev && meta.ino() == self.ino {
                let _ = fs::remove_file(&self.path);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};
    static NEXT: AtomicUsize = AtomicUsize::new(0);

    struct Temp(PathBuf);
    impl Temp {
        fn new() -> Self {
            let p = std::env::temp_dir().join(format!("amfl-instance-{}-{}", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed)));
            fs::create_dir(&p).unwrap();
            Self(p)
        }
    }
    impl Drop for Temp {
        fn drop(&mut self) { let _ = fs::remove_dir_all(&self.0); }
    }

    #[test]
    fn second_instance_cannot_take_lock_and_released_lock_can_be_reused() {
        let dir = Temp::new();
        let first = InstanceLock::acquire(&dir.0).unwrap();
        assert!(InstanceLock::acquire(&dir.0).is_err());
        drop(first);
        assert!(InstanceLock::acquire(&dir.0).is_ok());
    }

    #[test]
    fn reject_regular_file_and_symlink_socket_paths_without_destroying_them() {
        let dir = Temp::new();
        let path = dir.0.join("daemon.sock");
        fs::write(&path, b"do not delete").unwrap();
        assert!(SocketLease::bind(&path).is_err());
        assert_eq!(fs::read(&path).unwrap(), b"do not delete");
        let linked = dir.0.join("worker.sock");
        std::os::unix::fs::symlink(&path, &linked).unwrap();
        assert!(SocketLease::bind(&linked).is_err());
        assert!(fs::symlink_metadata(&linked).unwrap().file_type().is_symlink());
    }
}
