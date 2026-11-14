# Superflow squad snapshot

`squads.js` is an unchanged copy of Superflow's `references/squads-plasma.js`,
captured on 2026-11-14 from the local worktree based on
`e5e37a861a6dc252c16e93cd6813b885744f293e`. The source was untracked at capture;
the base commit does not contain this script.

SHA-256: `f198f7bc56e52e49a38f73b05d393eca43b99efcedd9f3971b0b2c3b9193f626`.
The digest test pins this snapshot, not the current upstream source.

To refresh intentionally, copy `references/squads-plasma.js` from a supplied
Superflow checkout into `squads.js`, record its revision/worktree status and
SHA-256 here, update the digest assertion in `../squads.rs`, then run:

```sh
cargo test -p plasma-workflow
cargo clippy -p plasma-workflow --all-targets -- -D warnings
```

The test uses the real embedded QuickJS driver and durable SQLite journal with
a fake Runner returning local structured worker results and capturing Endurance
effects. No provider, CLI authentication, Endurance server or paid API is used.
It checks dependency ordering, worker failure propagation, independent work,
identity shape (`kind`/`agentId`), report ordering and keys, successful-effect
replay without redispatch, and fail-closed configuration/report errors. Workers
that returned errors are retried on replay by the existing driver; their
successful reports are still reused. It does not establish
production read-only enforcement, full effective prompt snapshot correctness,
worktree isolation, CLI/server acceptance or remote exactly-once delivery.
