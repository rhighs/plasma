# Upstream history

Plasma started as a fork of [OpenCode v2](https://github.com/anomalyco/opencode) (`v2` branch, commit `c0d49f101c3079f4fb3f08af4026fb5cb0873745`, 2026-09-27). The original TypeScript server, runtime, and CLI were replaced completely by the Rust workspace under `crates/` and removed at cutover (the earlier code remains only in git history).

Upstream commits are no longer merged. Treat any `upstream` remote purely as a reference and port ideas by hand into the Rust crates.

## Key differences

- **Separate namespace**: Binary, config, data paths, and environment variables all use `plasma` (`~/.plasma`, `~/.local/share/plasma`). Installed `opencode` data and `opencode.json` stay completely separate.
- **External IDs**: Identifiers owned by outside services keep their upstream spelling (models.dev provider IDs, OAuth client IDs, and the Codex `originator`).
- **Native Anthropic wire**: Anthropic models talk directly to the Anthropic Messages API.
- **No default hosted telemetry or backend**: Plasma makes no runtime calls to Anomaly or OpenCode endpoints. The two opt-in exceptions are the `opencode` (`https://opencode.ai/zen/v1`) and `opencode-go` (`https://opencode.ai/inference/go/openai/v1`) provider presets, which only contact `opencode.ai` if you explicitly connect them with `/connect opencode <key>`, `/connect opencode-go <key>`, or `OPENCODE_API_KEY`.
