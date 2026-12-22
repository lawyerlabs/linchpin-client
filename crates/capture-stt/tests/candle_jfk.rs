use capture_stt::Transcriber;
#[cfg(feature = "candle")]
#[test]
fn candle_transcribes_jfk() {
    let dir = std::env::var("CAPTURE_CANDLE_DIR").unwrap_or_else(|_| "/tmp/candle-tiny".into());
    let wav = std::env::var("CAPTURE_WAV").unwrap_or_else(|_| "/tmp/jfk.wav".into());
    let bytes = std::fs::read(&wav).unwrap();
    let start = std::time::Instant::now();
    let out = capture_stt::candle_whisper::CandleTranscriber::new(dir.into())
        .transcribe(&[bytes])
        .unwrap();
    eprintln!("candle: {out:?} in {:.2}s", start.elapsed().as_secs_f64());
    assert!(out.to_lowercase().contains("fellow americans"), "unexpected transcript: {out}");
}
