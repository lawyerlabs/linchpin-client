//! A lock file that is unlocked when it is dropped.
//!
//! To close the file is not sufficient. A process that another thread starts at that moment
//! holds a copy of the open file for a short time, and that copy keeps the lock.

use std::{
    fs::{File, TryLockError},
    ops::{Deref, DerefMut},
};

#[derive(Debug)]
pub struct Locked(File);

impl Locked {
    pub(crate) fn exclusive(file: File) -> Result<Self, TryLockError> {
        file.try_lock()?;
        Ok(Self(file))
    }

    pub(crate) fn shared(file: File) -> Result<Self, TryLockError> {
        file.try_lock_shared()?;
        Ok(Self(file))
    }
}

impl Deref for Locked {
    type Target = File;

    fn deref(&self) -> &File {
        &self.0
    }
}

impl DerefMut for Locked {
    fn deref_mut(&mut self) -> &mut File {
        &mut self.0
    }
}

impl Drop for Locked {
    fn drop(&mut self) {
        // The close that follows also releases the lock.
        let _ = self.0.unlock();
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    #[test]
    fn a_copy_of_the_open_file_does_not_keep_the_lock() {
        let path = tempfile::NamedTempFile::new().unwrap();
        let open = || File::options().write(true).open(path.path()).unwrap();
        let lock = Locked::exclusive(open()).unwrap();
        let _copy = lock.try_clone().unwrap();
        assert!(Locked::exclusive(open()).is_err());
        drop(lock);
        assert!(Locked::exclusive(open()).is_ok());
    }
}
