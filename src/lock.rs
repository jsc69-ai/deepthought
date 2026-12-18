//! Prozessübergreifende, nicht blockierende Sperre für eigene Modellwechsel.
//!
//! CLI und TUI verwenden dieselbe Sperrdatei, damit eigene Wechsel nie
//! parallel laufen. Fremde Clients wie Open WebUI werden nicht gesperrt.

use std::env;
use std::fs::{self, File, OpenOptions};
use std::io;
use std::path::{Path, PathBuf};

#[derive(Debug)]
pub(crate) enum LockError {
    Busy,
    Io(String),
}

/// Hält die exklusive Sperre, solange das Objekt lebt.
pub(crate) struct SwitchLock {
    file: File,
}

impl SwitchLock {
    pub(crate) fn acquire() -> Result<Self, LockError> {
        let directory = lock_directory()?;
        Self::acquire_in(&directory)
    }

    pub(crate) fn acquire_in(directory: &Path) -> Result<Self, LockError> {
        create_private_dir(directory).map_err(LockError::Io)?;
        let path = directory.join("switch.lock");
        let mut options = OpenOptions::new();
        options.create(true).truncate(false).read(true).write(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        let file = options.open(&path).map_err(|error| {
            LockError::Io(format!(
                "Sperrdatei '{}' kann nicht geöffnet werden: {error}",
                path.display()
            ))
        })?;
        match fs2::FileExt::try_lock_exclusive(&file) {
            Ok(()) => Ok(Self { file }),
            Err(error) if error.kind() == io::ErrorKind::WouldBlock => Err(LockError::Busy),
            Err(error) => Err(LockError::Io(format!(
                "Sperrdatei '{}' kann nicht gesperrt werden: {error}",
                path.display()
            ))),
        }
    }
}

impl Drop for SwitchLock {
    fn drop(&mut self) {
        let _ = fs2::FileExt::unlock(&self.file);
    }
}

fn lock_directory() -> Result<PathBuf, LockError> {
    if let Some(runtime) = env::var_os("XDG_RUNTIME_DIR")
        && !runtime.is_empty()
    {
        return Ok(PathBuf::from(runtime).join("deepthought"));
    }
    if let Some(home) = env::var_os("HOME")
        && !home.is_empty()
    {
        return Ok(PathBuf::from(home).join(".cache").join("deepthought"));
    }
    Err(LockError::Io(
        "Weder XDG_RUNTIME_DIR noch HOME gesetzt; Sperrdatei kann nicht angelegt werden."
            .to_owned(),
    ))
}

fn create_private_dir(directory: &Path) -> Result<(), String> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
        fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(directory)
            .map_err(|error| {
                format!(
                    "Sperrverzeichnis '{}' kann nicht angelegt werden: {error}",
                    directory.display()
                )
            })?;
        fs::set_permissions(directory, fs::Permissions::from_mode(0o700)).map_err(|error| {
            format!(
                "Rechte des Sperrverzeichnisses '{}' können nicht gesetzt werden: {error}",
                directory.display()
            )
        })?;
        Ok(())
    }
    #[cfg(not(unix))]
    {
        fs::create_dir_all(directory).map_err(|error| {
            format!(
                "Sperrverzeichnis '{}' kann nicht angelegt werden: {error}",
                directory.display()
            )
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    #[test]
    fn second_lock_is_busy_until_first_is_released() {
        let directory = TempDir::new().expect("Tempdir");

        let first = SwitchLock::acquire_in(directory.path()).expect("erste Sperre");
        assert!(matches!(
            SwitchLock::acquire_in(directory.path()),
            Err(LockError::Busy)
        ));

        drop(first);
        let second = SwitchLock::acquire_in(directory.path()).expect("Sperre nach Freigabe");
        drop(second);
    }

    #[cfg(unix)]
    #[test]
    fn lock_directory_and_lock_file_use_private_permissions() {
        use std::os::unix::fs::PermissionsExt;

        let parent = TempDir::new().expect("Tempdir");
        let directory = parent.path().join("deepthought");
        let _lock = SwitchLock::acquire_in(&directory).expect("Sperre");

        let dir_mode = fs::metadata(&directory)
            .expect("Sperrverzeichnis")
            .permissions()
            .mode()
            & 0o777;
        let file_mode = fs::metadata(directory.join("switch.lock"))
            .expect("Sperrdatei")
            .permissions()
            .mode()
            & 0o777;
        assert_eq!(dir_mode, 0o700);
        assert_eq!(file_mode, 0o600);
    }
}
