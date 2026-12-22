//! Pure-Rust Whisper backend via `candle-transformers`.
//!
//! No C++ toolchain required. Model files (config.json, tokenizer.json,
//! model.safetensors) come from a Hugging Face `openai/whisper-*` repo;
//! weights are Apache-2.0 (OpenAI Whisper). Decode loop adapted from the
//! candle-examples Whisper example (MIT OR Apache-2.0), greedy, no
//! timestamps. Input chunks must be PCM16 WAV (see `whisper::decode_wav`).

#![deny(unsafe_code)]

use crate::whisper::{decode_wav, resample_to_16k};
use crate::{Transcriber, TranscribeError};
use byteorder::ByteOrder;
use candle::{Device, IndexOp, Tensor};
use candle_nn::{ops::softmax, VarBuilder};
use candle_transformers::models::whisper::{self as m, audio, Config};
use tokenizers::Tokenizer;

fn token_id(tokenizer: &Tokenizer, token: &str) -> Result<u32, TranscribeError> {
    if let Some(id) = tokenizer.token_to_id(token) {
        return Ok(id);
    }
    // Fixed special-token ids in the OpenAI Whisper vocab (tokenizer.json).
    let fixed: &[(&str, u32)] = &[
        ("< |endoftext|>", 50257),
        ("< |startoftranscript|>", 50258),
        ("< |en|>", 50259),
        ("< |transcribe|>", 50359),
        ("< |notimestamps|>", 50363),
    ];
    fixed
        .iter()
        .find(|(t, _)| *t == token)
        .map(|(_, id)| *id)
        .ok_or_else(|| TranscribeError(format!("token not found: {token}")))
}

pub struct CandleTranscriber {
    dir: std::path::PathBuf,
}

impl CandleTranscriber {
    pub fn new(dir: std::path::PathBuf) -> Self {
        Self { dir }
    }
}

impl Transcriber for CandleTranscriber {
    fn transcribe(&self, chunks: &[Vec<u8>]) -> Result<String, TranscribeError> {
        if chunks.is_empty() {
            return Err(TranscribeError("no chunks".into()));
        }
        let mut samples: Vec<f32> = Vec::new();
        for chunk in chunks {
            let (rate, decoded) = decode_wav(chunk)?;
            samples.extend(resample_to_16k(rate, &decoded));
        }
        let device = Device::Cpu;
        let config: Config = serde_json::from_str(
            &std::fs::read_to_string(self.dir.join("config.json"))
                .map_err(|e| TranscribeError(format!("config: {e}")))?,
        )
        .map_err(|e| TranscribeError(format!("config parse: {e}")))?;
        let tokenizer = Tokenizer::from_file(self.dir.join("tokenizer.json"))
            .map_err(|e| TranscribeError(format!("tokenizer: {e}")))?;
        let weights = self.dir.join("model.safetensors");
        // SAFETY: the mmaped weights file is read-only and never mutated
        // while mapped; candle's mmaped loader requires unsafe by API.
        #[allow(unsafe_code)]
        let vb = unsafe { VarBuilder::from_mmaped_safetensors(&[weights], m::DTYPE, &device) }
            .map_err(|e| TranscribeError(format!("weights: {e}")))?;
        let mut model = m::model::Whisper::load(&vb, config.clone())
            .map_err(|e| TranscribeError(format!("model load: {e}")))?;

        let mel_bytes = include_bytes!("melfilters.bytes");
        let mut mel_filters = vec![0f32; mel_bytes.len() / 4];
        byteorder::LittleEndian::read_f32_into(mel_bytes, &mut mel_filters);
        let mel = audio::pcm_to_mel(&config, &samples, &mel_filters);
        let mel_len = mel.len();
        let mel = Tensor::from_vec(mel, (1, config.num_mel_bins, mel_len / config.num_mel_bins), &device)
            .map_err(|e| TranscribeError(format!("mel tensor: {e}")))?;

        let suppress: Vec<f32> = (0..config.vocab_size as u32)
            .map(|i| if config.suppress_tokens.contains(&i) { f32::NEG_INFINITY } else { 0.0 })
            .collect();
        let suppress_tokens = Tensor::new(suppress.as_slice(), &device)
            .map_err(|e| TranscribeError(format!("suppress: {e}")))?;
        let sot = token_id(&tokenizer, m::SOT_TOKEN)?;
        let transcribe_tok = token_id(&tokenizer, m::TRANSCRIBE_TOKEN)?;
        let notimestamps = token_id(&tokenizer, m::NO_TIMESTAMPS_TOKEN)?;
        let eot = token_id(&tokenizer, m::EOT_TOKEN)?;

        let audio_features = model
            .encoder
            .forward(&mel, true)
            .map_err(|e| TranscribeError(format!("encoder: {e}")))?;
        let en = token_id(&tokenizer, "< |en|>")?;
        let mut tokens = vec![sot, en, transcribe_tok, notimestamps];
        let sample_len = config.max_target_positions / 2;
        for i in 0..sample_len {
            let tokens_t = Tensor::new(tokens.as_slice(), &device)
                .map_err(|e| TranscribeError(format!("tokens: {e}")))?
                .unsqueeze(0)
                .map_err(|e| TranscribeError(format!("unsqueeze: {e}")))?;
            let ys = model
                .decoder
                .forward(&tokens_t, &audio_features, i == 0)
                .map_err(|e| TranscribeError(format!("decoder: {e}")))?;
            let (_, seq_len, _) = ys.dims3().map_err(|e| TranscribeError(format!("dims: {e}")))?;
            let logits = model
                .decoder
                .final_linear(&ys.i((..1, seq_len - 1..)).map_err(|e| TranscribeError(format!("slice: {e}")))?)
                .map_err(|e| TranscribeError(format!("final_linear: {e}")))?
                .i(0)
                .and_then(|t| t.i(0))
                .map_err(|e| TranscribeError(format!("logits: {e}")))?;
            let logits = logits
                .broadcast_add(&suppress_tokens)
                .map_err(|e| TranscribeError(format!("suppress add: {e}")))?;
            let logits_v: Vec<f32> = logits.to_vec1().map_err(|e| TranscribeError(format!("logits vec: {e}")))?;
            let next = logits_v
                .iter()
                .enumerate()
                .max_by(|(_, u), (_, v)| u.total_cmp(v))
                .map(|(i, _)| i as u32)
                .unwrap();
            tokens.push(next);
            if next == eot || tokens.len() > config.max_target_positions {
                break;
            }
            let _ = softmax(&logits, candle::D::Minus1);
        }
        tokenizer
            .decode(&tokens, true)
            .map_err(|e| TranscribeError(format!("decode: {e}")))
    }
}
