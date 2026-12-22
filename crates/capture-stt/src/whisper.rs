//! Whisper backend for Capture, behind the `whisper-rs` feature.
//!
//! Local batch transcription only. Input chunks must be PCM16 WAV; other
//! containers are rejected so the session fails truthfully with audio
//! retained. Model: ggml MIT weights (see `standards/licences.md`).

#![forbid(unsafe_code)]

#[cfg(feature = "whisper-rs")]
use crate::Transcriber;
use crate::TranscribeError;

/// Decode a PCM16 WAV byte slice into (sample_rate, i16 samples).
/// Rejects non-WAV, non-PCM, and non-16-bit input.
pub fn decode_wav(bytes: &[u8]) -> Result<(u32, Vec<i16>), TranscribeError> {
    let bad = || TranscribeError("chunk is not PCM16 WAV".into());
    if bytes.len() < 44 || &bytes[0..4] != b"RIFF" || &bytes[8..12] != b"WAVE" {
        return Err(bad());
    }
    let mut pos = 12usize;
    let mut sample_rate = 0u32;
    let mut data: Option<&[u8]> = None;
    while pos + 8 <= bytes.len() {
        let id = &bytes[pos..pos + 4];
        let size = u32::from_le_bytes(bytes[pos + 4..pos + 8].try_into().unwrap()) as usize;
        let start = pos + 8;
        let end = (start + size).min(bytes.len());
        if id == b"fmt " {
            if size < 16 {
                return Err(bad());
            }
            let format = u16::from_le_bytes(bytes[start..start + 2].try_into().unwrap());
            let bits = u16::from_le_bytes(bytes[start + 14..start + 16].try_into().unwrap());
            sample_rate = u32::from_le_bytes(bytes[start + 4..start + 8].try_into().unwrap());
            if format != 1 || bits != 16 {
                return Err(bad());
            }
        } else if id == b"data" {
            data = Some(&bytes[start..end]);
        }
        pos = start + size + (size % 2);
    }
    let data = data.ok_or_else(bad)?;
    let samples = data
        .as_chunks::<2>().0.iter()
        .map(|c| i16::from_le_bytes([c[0], c[1]]))
        .collect();
    Ok((sample_rate, samples))
}

/// Linear resample i16 samples to 16 kHz mono f32.
pub fn resample_to_16k(rate: u32, samples: &[i16]) -> Vec<f32> {
    if rate == 16000 {
        return samples.iter().map(|s| *s as f32 / 32768.0).collect();
    }
    let ratio = rate as f64 / 16000.0;
    let out_len = (samples.len() as f64 / ratio) as usize;
    (0..out_len)
        .map(|i| {
            let src = i as f64 * ratio;
            let lo = src.floor() as usize;
            let hi = (lo + 1).min(samples.len().saturating_sub(1));
            let frac = (src - lo as f64) as f32;
            let a = samples.get(lo).copied().unwrap_or(0) as f32;
            let b = samples.get(hi).copied().unwrap_or(0) as f32;
            (a + (b - a) * frac) / 32768.0
        })
        .collect()
}

#[cfg(feature = "whisper-rs")]
/// whisper-rs backed transcriber. Loads the model on each call (v1: simple
/// and safe); a long-lived context is a later optimization.
#[cfg(feature = "whisper-rs")]
pub struct WhisperTranscriber {
    model_path: std::path::PathBuf,
}

#[cfg(feature = "whisper-rs")]
impl WhisperTranscriber {
    pub fn new(model_path: std::path::PathBuf) -> Self {
        Self { model_path }
    }
}

#[cfg(feature = "whisper-rs")]
impl Transcriber for WhisperTranscriber {
    fn transcribe(&self, chunks: &[Vec<u8>]) -> Result<String, TranscribeError> {
        if chunks.is_empty() {
            return Err(TranscribeError("no chunks".into()));
        }
        let mut samples: Vec<f32> = Vec::new();
        for chunk in chunks {
            let (rate, decoded) = decode_wav(chunk)?;
            samples.extend(resample_to_16k(rate, &decoded));
        }
        let ctx = whisper_rs::WhisperContext::new_with_params(
            &self.model_path,
            whisper_rs::WhisperContextParameters::default(),
        )
        .map_err(|e| TranscribeError(format!("model load failed: {e}")))?;
        let mut state = ctx.create_state().map_err(|e| TranscribeError(format!("state: {e}")))?;
        let mut params = whisper_rs::FullParams::new(whisper_rs::SamplingStrategy::Greedy { best_of: 1 });
        params.set_language(Some("en"));
        params.set_print_special(false);
        params.set_print_progress(false);
        params.set_print_realtime(false);
        params.set_print_timestamps(false);
        state
            .full(params, &samples)
            .map_err(|e| TranscribeError(format!("inference failed: {e}")))?;
        let mut text = String::new();
        for segment in state.as_iter() {
            text.push_str(&segment.to_string());
        }
        Ok(text.trim().to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wav_16k(samples: &[i16]) -> Vec<u8> {
        let mut out = Vec::new();
        let data_len = (samples.len() * 2) as u32;
        out.extend_from_slice(b"RIFF");
        out.extend_from_slice(&(36 + data_len).to_le_bytes());
        out.extend_from_slice(b"WAVEfmt ");
        out.extend_from_slice(&16u32.to_le_bytes());
        out.extend_from_slice(&1u16.to_le_bytes()); // PCM
        out.extend_from_slice(&1u16.to_le_bytes()); // mono
        out.extend_from_slice(&16000u32.to_le_bytes());
        out.extend_from_slice(&32000u32.to_le_bytes());
        out.extend_from_slice(&2u16.to_le_bytes());
        out.extend_from_slice(&16u16.to_le_bytes());
        out.extend_from_slice(b"data");
        out.extend_from_slice(&data_len.to_le_bytes());
        for s in samples {
            out.extend_from_slice(&s.to_le_bytes());
        }
        out
    }

    #[test]
    fn decode_and_resample_roundtrip() {
        let (rate, samples) = decode_wav(&wav_16k(&[0, 16384, -16384, 32767])).unwrap();
        assert_eq!(rate, 16000);
        assert_eq!(samples.len(), 4);
        let f = resample_to_16k(rate, &samples);
        assert!((f[1] - 0.5).abs() < 0.001);
    }

    #[test]
    fn rejects_non_wav() {
        assert!(decode_wav(b"not audio").is_err());
    }
}
