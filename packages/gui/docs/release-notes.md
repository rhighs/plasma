Supercode GUI 2.0.19 adds the full Codex model catalog and provider connections directly in the desktop app.

- The Codex picker loads every page, includes models hidden from the default CLI picker, and refreshes when opened.
- Use `/models` to browse models and `/connect` or **Connect provider** to add providers with an API key, browser/device authorization, or CLI sign-in.
- Add custom OpenAI Chat Completions, OpenAI Responses, and Anthropic Messages endpoints with model discovery or manual model IDs.
- Provider connections use the Supercode server and are shared with the TUI. Configured models appear under the Supercode tab.

## Downloads

The release workflow builds the packages below. A draft release may have an incomplete set of attachments; download only the packages attached to that release.

| Platform | Package |
| --- | --- |
| Windows x64 | `Supercode_*_x64-setup.exe` installer; `Supercode_*_windows-x64.zip` portable executable |
| macOS Apple Silicon | `Supercode_*_aarch64.dmg`; `Supercode_*_macos-arm64.app.tar.gz` |
| macOS Intel | `Supercode_*_x64.dmg`; `Supercode_*_macos-x64.app.tar.gz` |
| Ubuntu / Debian x64 | `Supercode_*_amd64.deb` |
| Fedora / Enterprise Linux 10 x64 | `Supercode-*.rpm` |
| Linux x64 | `Supercode_*_amd64.AppImage` (requires host WebKitGTK 4.1) |

Run the Windows installer, drag the macOS app from its DMG into Applications, or install the Linux package using apt/dnf. The portable Windows archive contains `supercode-gui.exe`. `SHA256SUMS` covers all attached files. See the [GUI installation guide](https://github.com/superaligned-to/supercode/blob/main/packages/gui/README.md) for details.

## Preview limitations

The desktop port is still in progress. The GUI does not bundle or start a Supercode server: start it separately with `bun run dev service start` from a checkout, configure a provider, then select Supercode. Claude Code and Codex require their own installed and authenticated CLIs. Legacy SSH host auto-installation is unavailable.

Windows builds are unsigned. macOS packages are ad-hoc signed and are not Apple-notarized; downloaded builds may require approval in Privacy & Security. There are no automatic updates; install newer packages from GitHub Releases. The app has separate storage from its upstream predecessor, and existing sessions are not automatically migrated.
