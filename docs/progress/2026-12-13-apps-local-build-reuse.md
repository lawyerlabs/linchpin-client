# Reuse local-runner Rust build output

Sign and Share workflows keep Cargo output under the runner's persistent tool
cache, scoped by repository ID and product. Checkout cleanup no longer removes
the compiled dependencies, and simultaneous Sign/Share jobs have separate target
directories. Cargo supplies its normal per-target build locking and fingerprint
invalidation; dependency pins and test coverage are unchanged.

The local commands remain runnable without GitHub Actions. This configuration
avoids requiring a hosted cache upload/download or introducing another cache
action. Reuse is per runner; the first build on a different runner is still cold.
It has not been verified through an actual Actions run in this preparation.
