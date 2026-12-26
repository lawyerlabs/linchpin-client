# CI coverage gaps, Rust pin and Cargo cache

Some changes passed `ci-gate` without the tests that apply to them. An Auth change
did not start the app tests that use the Auth server. A change to the
`firm-apps` contract fixtures did not start the Rust tests that read them. No
workflow ran the tests of `convert-cli`, `sendmail`, `linchpin-theme`, the edge,
the recipient relay or the firm Python tools. They now run.

CI uses Rust 1.100.1, set in `.github/actions/ensure-rust/action.yml`. The images
still build with Rust 1.95.0.

## Cargo cache measurement

All three runs checked every app group. The last two also check the three added crates.

| Run | Cache | Dependency builds | Clippy | Tests | Job |
| --- | --- | --- | --- | --- | --- |
| 52004780335 | shared key, 377 MB | not counted | 7.7 min | 23.6 min | about 35 min |
| 52014510643 | key for each job, empty | 1,638 | 9.2 min | 26.4 min | 40.9 min |
| 52020062532 | key for each job, 1,574 MB | 0 | 0.7 min | 3.9 min | 6.6 min |

Two limits remain:

- The first successful run for a key saves the cache. If that run checks only some
  apps, later runs compile the other dependencies again. A `Cargo.lock` change
  selects all apps, so its first run normally saves a full cache.
- The repository had 10.5 GB of caches after these runs. GitHub can remove old
  caches above its limit, and the next run is then slow.
