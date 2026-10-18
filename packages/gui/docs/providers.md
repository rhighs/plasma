# Agent setup

Supercode GUI ships three agent adapters:

| Agent | Setup |
| --- | --- |
| Supercode | Start the local server with `bun run dev service start` from the checkout, then use **Connect provider** in the GUI model picker or **Settings → Providers**. |
| Claude Code | Install and authenticate the CLI using its [official guide](https://code.claude.com/docs/en/setup). |
| Codex | Install and authenticate the CLI using its [official guide](https://developers.openai.com/codex/cli). |

Choose an agent in the desktop app after opening a project folder. One configured adapter is enough. Supercode uses server-owned sessions and configured providers/models; the CLI adapters reuse their respective local installations and credentials.

## Models and provider connections

Open the model picker beside the composer, or type `/models`. The Codex tab loads the full catalog from your installed Codex CLI, including models hidden from its default picker and all result pages. Reasoning and service-tier options come from that catalog. The list refreshes when opened; it is not a hard-coded list or a guarantee of account access to every model.

Click **Connect provider** at the bottom of the picker, type `/connect`, or open **Settings → Providers → Model providers**. Search for a provider and select its API-key, browser/device sign-in, or CLI sign-in method. The server supplies the available methods and any additional fields. These connections use the same API and credential store as the Supercode TUI. Connected models appear under the **Supercode** tab, grouped by provider. Codex CLI sign-in remains separate from connecting an OpenAI provider to Supercode.

For local models and gateways, choose **Add custom provider**. Enter a name, unique provider ID, API format, and base URL (including `/v1` when required). Add a key if the endpoint needs one. **Test connection and discover models** queries the endpoint's model list; you can also enter model IDs manually. Select the models to expose and fill in their context limits, then save. Custom providers support OpenAI Chat Completions, OpenAI Responses, and Anthropic Messages. Provider settings are stored in Supercode's global configuration; keys go to its credential store, not the GUI's browser storage.

If provider discovery cannot connect, start the Supercode server and retry. If a browser cannot open automatically, copy the authorization URL from the dialog. Closing an unfinished sign-in cancels its server attempt.

See the [root quickstart](../../../README.md#quickstart-5-minutes) for provider configuration and the [GUI README](../README.md#run-the-desktop-app) for service discovery. Legacy SSH host auto-installation is unavailable in this desktop fork.
