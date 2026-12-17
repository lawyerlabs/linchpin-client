//! Read-only PDF preview for LinchpinSign (#163).
//!
//! One worker thread per document renders pages into a byte-bounded LRU texture cache.
//! The pane drops events from other documents and shows truthful states throughout.
//! Threading and raster rendering are native-only; the module is excluded on wasm32.

pub mod cache;
pub mod engine;
pub mod pane;
pub mod plan;
pub mod source;
pub mod worker;
