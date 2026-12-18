//! Ciphertext parts on disk: one file per part, `<root>/<share id>/<object>.<part>`. A part is
//! written to a temporary name in the same folder and renamed into place under the store lock,
//! so a part file is always whole.

use linchpin_share_workflow::keys::ShareId;
use std::io;
use std::path::PathBuf;

#[derive(Debug, Clone)]
pub struct Blobs {
    root: PathBuf,
}

impl Blobs {
    pub fn open(root: PathBuf) -> io::Result<Self> {
        std::fs::create_dir_all(&root)?;
        Ok(Self { root })
    }

    pub fn root(&self) -> &std::path::Path {
        &self.root
    }

    fn share_dir(&self, id: &ShareId) -> PathBuf {
        self.root.join(id.encode())
    }

    pub fn part_path(&self, id: &ShareId, object: u32, part: u32) -> PathBuf {
        self.share_dir(id).join(format!("{object}.{part}"))
    }

    /// A fresh temporary path in the share's folder. The folder is created if needed.
    pub fn temp_path(&self, id: &ShareId) -> io::Result<PathBuf> {
        let dir = self.share_dir(id);
        std::fs::create_dir_all(&dir)?;
        let mut rnd = [0u8; 8];
        linchpin_share_workflow::os_random(&mut rnd).map_err(|_| io::Error::other("random source failed"))?;
        let name: String = rnd.iter().map(|b| format!("{b:02x}")).collect();
        Ok(dir.join(format!(".tmp-{name}")))
    }

    /// Removes a share's folder and everything in it. A missing folder is fine.
    pub fn remove_share(&self, id: &ShareId) -> io::Result<()> {
        match std::fs::remove_dir_all(self.share_dir(id)) {
            Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
            _ => Ok(()),
        }
    }
}
