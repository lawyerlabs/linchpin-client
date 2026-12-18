//! The compiled viewer module of spec §10.2: the wasm-bindgen glue and the wasm binary, read
//! once at start-up from `--viewer-dir` and served from memory. The public surface refuses to
//! start without them.

use axum::body::Bytes;
use std::path::Path;

/// Most bytes one viewer file may be. A real module is far smaller.
const MAX_FILE: u64 = 16 * 1024 * 1024;

/// The viewer module (spec §10.2): `viewer.js`, the wasm-bindgen glue, and `viewer_bg.wasm`,
/// the compiled module.
#[derive(Debug, Clone)]
pub struct ViewerFiles {
    pub js: Bytes,
    pub wasm: Bytes,
}

impl ViewerFiles {
    /// Reads exactly `viewer.js` and `viewer_bg.wasm` from `dir`. A missing, empty or oversized
    /// file, or a wasm without the module magic, is refused with an error that names the file
    /// and never quotes file contents.
    pub fn load(dir: &Path) -> Result<ViewerFiles, String> {
        let js = read(&dir.join("viewer.js"))?;
        let wasm = read(&dir.join("viewer_bg.wasm"))?;
        if !wasm.starts_with(b"\0asm") {
            return Err(format!("{} is not a WebAssembly module", dir.join("viewer_bg.wasm").display()));
        }
        Ok(ViewerFiles { js, wasm })
    }
}

/// Reads one viewer file, refusing an empty or oversized one. The size comes from the metadata
/// first, so an oversized file is never read.
fn read(path: &Path) -> Result<Bytes, String> {
    let size = std::fs::metadata(path).map_err(|e| format!("cannot read {}: {}", path.display(), e.kind()))?.len();
    if size == 0 {
        return Err(format!("{} is empty", path.display()));
    }
    if size > MAX_FILE {
        return Err(format!("{} is over 16 MiB", path.display()));
    }
    let bytes = std::fs::read(path).map_err(|e| format!("cannot read {}: {}", path.display(), e.kind()))?;
    if bytes.is_empty() {
        return Err(format!("{} is empty", path.display()));
    }
    Ok(Bytes::from(bytes))
}

#[cfg(test)]
mod tests {
    use super::*;

    type Test = Result<(), Box<dyn std::error::Error>>;

    #[test]
    fn load_reads_a_good_directory() -> Test {
        let dir = tempfile::tempdir()?;
        std::fs::write(dir.path().join("viewer.js"), b"export default init;\n")?;
        std::fs::write(dir.path().join("viewer_bg.wasm"), b"\0asm\x01\x00\x00\x00")?;
        let files = ViewerFiles::load(dir.path())?;
        assert_eq!(&files.js[..], b"export default init;\n");
        assert_eq!(&files.wasm[..], b"\0asm\x01\x00\x00\x00");
        Ok(())
    }

    #[test]
    fn load_names_the_missing_file() -> Test {
        let dir = tempfile::tempdir()?;
        let Err(message) = ViewerFiles::load(dir.path()) else { return Err("load accepted an empty directory".into()) };
        assert!(message.contains("viewer.js"), "{message}");
        Ok(())
    }

    #[test]
    fn load_refuses_an_empty_file() -> Test {
        let dir = tempfile::tempdir()?;
        std::fs::write(dir.path().join("viewer.js"), b"")?;
        std::fs::write(dir.path().join("viewer_bg.wasm"), b"\0asm")?;
        let Err(message) = ViewerFiles::load(dir.path()) else { return Err("load accepted an empty glue file".into()) };
        assert!(message.contains("viewer.js"), "{message}");
        Ok(())
    }

    #[test]
    fn load_refuses_a_wasm_without_the_magic() -> Test {
        let dir = tempfile::tempdir()?;
        std::fs::write(dir.path().join("viewer.js"), b"init")?;
        std::fs::write(dir.path().join("viewer_bg.wasm"), b"not a module")?;
        let Err(message) = ViewerFiles::load(dir.path()) else { return Err("load accepted a non-wasm file".into()) };
        assert!(message.contains("viewer_bg.wasm"), "{message}");
        assert!(!message.contains("not a module"), "{message}: the message never quotes contents");
        Ok(())
    }
}
