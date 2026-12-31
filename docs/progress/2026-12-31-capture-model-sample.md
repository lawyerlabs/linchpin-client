# Capture speech model sample (2026-12-31)

The pinned `openai/whisper-tiny` files matched the guided setup hashes. The
app's Candle transcriber ran them locally on 12.36 seconds of clear English
speech generated with Flite. The clip had one speaker and no background noise.
There were three word errors in a 39-word reference (7.69% word error rate,
ignoring case and punctuation). It misheard the name and “will send” in the
sentence “Olivia will send the revised report before lunch.”

Inference including model load took 42.88 seconds (3.47 seconds of processing
per second of speech). Peak process memory was 434 MiB. This was the developer
build's decoder on a heavily loaded WSL2 development machine with 16 logical
CPUs and the Rayon thread count set to two. It was not a release speed benchmark. It does
not test a real meeting, microphone, browser, different accents, background
noise or long recordings.
