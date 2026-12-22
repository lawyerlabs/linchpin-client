use capture_stt::Transcriber;
#[cfg(feature = "whisper-rs")]
#[test]
fn whisper_rs_transcribes_jfk() {
    let model = std::env::var("CAPTURE_MODEL").unwrap_or_else(|_| "/tmp/ggml-tiny.bin".into());
    let wav = std::env::var("CAPTURE_WAV").unwrap_or_else(|_| "/tmp/jfk.wav".into());
    let bytes = std::fs::read(&wav).unwrap();
    let start = std::time::Instant::now();
    let out = capture_stt::whisper::WhisperTranscriber::new(model.into())
        .transcribe(&[bytes])
        .unwrap();
    eprintln!("whisper-rs: {out:?} in {:.2}s", start.elapsed().as_secs_f64());
    assert!(out.to_lowercase().contains("fellow americans"), "unexpected transcript: {out}");
}
