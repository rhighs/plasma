# Agent setup

Supercode GUI ships three agent adapters:

| Agent | Setup |
| --- | --- |
| Supercode | Start the local server with `bun run dev service start` from the checkout. Configure a provider using the TUI's `/connect` or `/settings` flow. |
| Claude Code | Install and authenticate the CLI using its [official guide](https://code.claude.com/docs/en/setup). |
| Codex | Install and authenticate the CLI using its [official guide](https://developers.openai.com/codex/cli). |

Choose an agent in the desktop app after opening a project folder. One configured adapter is enough. Supercode uses server-owned sessions and configured providers/models; the CLI adapters reuse their respective local installations and credentials.

See the [root quickstart](../../../README.md#quickstart-5-minutes) for provider configuration and the [GUI README](../README.md#run-the-desktop-app) for service discovery. Legacy SSH host auto-installation is unavailable in this desktop fork.
