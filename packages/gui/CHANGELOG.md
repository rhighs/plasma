# Supercode GUI changelog

## [2.0.18] - 2026-10-17

- Added native desktop release packaging for Windows x64, macOS Apple Silicon and Intel, and Linux DEB, RPM, and AppImage.
- Replaced application branding, icons, installer artwork, persisted identifiers, and native executable names with Supercode.
- Isolated desktop storage under `dev.supercode.gui`.
- Renamed long-lived background agents to Assistants throughout frontend and native IPC.
- Added platform setup, installation, troubleshooting, and release instructions.
- Standardized Tauri build hooks on Bun and disabled unconfigured updater artifacts.
- Kept the existing Supercode server adapter and Claude Code/Codex CLI adapters.
- Replaced unavailable legacy SSH host downloads with an explicit manual-setup error.

This is the first packaged desktop preview. Earlier imported history and license provenance are recorded in [UPSTREAM.md](UPSTREAM.md).
