//! Applies changed field values to a Word file that staff edited.

use linchpin_draft_contract::Resolved;

use crate::{Input, Refused};

/// Rebuild the layout parts and update the named fields. `saved` holds the values that the file was
/// last written with. All other content stays as it is. A file that does not match `saved` is refused.
pub fn apply(_docx: &[u8], _saved: &Input, _values: &Resolved) -> Result<Vec<u8>, Refused> {
    todo!()
}
