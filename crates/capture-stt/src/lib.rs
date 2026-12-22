//! Batch local transcription for Capture.
//!
//! One approved backend implements [`Transcriber`]; the host calls it once,
//! after the last audio chunk lands on stop. No network calls in this path.

#![deny(unsafe_code)]

pub mod whisper;

#[cfg(feature = "candle")]
#[allow(unsafe_code)]
pub mod candle_whisper;

/// Error from a transcription backend. Carries no audio content.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TranscribeError(pub String);

impl std::fmt::Display for TranscribeError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "transcription failed: {}", self.0)
    }
}

impl std::error::Error for TranscribeError {}

/// Transcribe one session's audio chunks, in sequence order, into verbatim
/// text. Implementations must be local-only.
pub trait Transcriber: Send + Sync {
    fn transcribe(&self, chunks: &[Vec<u8>]) -> Result<String, TranscribeError>;
}

/// Deterministic test backend: returns the byte length of each chunk as
/// text, so fixture tests can assert exact output without a model.
#[derive(Debug, Default, Clone, Copy)]
pub struct TestTranscriber;

impl Transcriber for TestTranscriber {
    fn transcribe(&self, chunks: &[Vec<u8>]) -> Result<String, TranscribeError> {
        if chunks.is_empty() {
            return Err(TranscribeError("no chunks".into()));
        }
        Ok(chunks.iter().map(|c| c.len().to_string()).collect::<Vec<_>>().join(" "))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_transcriber_reports_chunk_lengths() {
        let out = TestTranscriber.transcribe(&[vec![1, 2, 3], vec![4, 5]]).unwrap();
        assert_eq!(out, "3 2");
    }

    #[test]
    fn test_transcriber_rejects_empty() {
        assert!(TestTranscriber.transcribe(&[]).is_err());
    }
}
