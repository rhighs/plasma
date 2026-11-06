# Server-owned Codex and Claude harnesses

Codex and Claude Code harness sessions are ordinary Plasma sessions with a different execution kind. The server, not
the TUI or desktop client, selects the CLI, starts and stops its contained process, retains the provider conversation
binding, and projects durable state. A client only reads that state and asks the server to create, submit, steer,
answer, or interrupt work.

This is intentionally narrower than a generic process API. A server never adopts a CLI process that it did not start,
and a client never supplies an executable path, profile, environment, PID, or credential through the public API.

## Configure the server

Put the `harness` block in the server configuration that the server reads, normally
`~/.config/plasma/plasma.jsonc`. Project configuration may select enabled providers or a default provider using
normal configuration precedence, but it cannot override a provider executable or profile. Those launch-local values are
accepted only from the server's configuration directory.

```jsonc
{
  "harness": {
    "enabled": true,
    "default": "codex",
    "providers": {
      "codex": {
        "enabled": true,
        // Omit this when `codex` is already on the server's PATH.
        "executable": "/opt/tools/codex",
        "profile": "/srv/plasma-profiles/codex-work"
      },
      "claude": {
        "enabled": false,
        "executable": "/opt/tools/claude",
        "profile": "/srv/plasma-profiles/claude-work"
      }
    }
  }
}
```

`harness.enabled` defaults to `false`. When it is enabled, each provider inherits that value unless its own `enabled`
field overrides it. `default` is optional and is only the preferred provider; it does not grant a client a way to run a
disabled or unavailable provider.

`profile` is optional. When configured, it must be a non-empty, whitespace-unpadded **absolute path to an existing
directory on the server**. It is not a label, project-relative path, or `~` shorthand. Plasma never resolves it
against a project or client machine. An empty, relative, whitespace-padded, missing, or non-directory value leaves the
provider in `configuration-required` state before the server probes or starts a provider; the directory is checked again
immediately before launch. For an accepted configuration value, the server passes only the provider's documented
configuration-root variable to the contained child:

| Provider | Child environment override |
| --- | --- |
| Codex | `CODEX_HOME=<absolute profile>` |
| Claude Code | `CLAUDE_CONFIG_DIR=<absolute profile>` |

The server builds a small child environment instead of forwarding its whole inherited environment. The profile path,
selected executable, inherited environment, credential files, process handles, and raw provider control messages never
appear in the generated client contract or client storage.

Every admitted launch also records an opaque `hcfg_<opaque-id>` effective server-configuration generation. It lets clients and
operators correlate the launch with the configuration generation that admitted it, without hashing or revealing a
profile path, profile contents, executable, environment, or authentication state. It is not a revision or fingerprint
of a provider-owned profile directory.

Set up provider authentication outside Plasma using the provider's normal server-side tooling and profile. Do not put
an API key, access token, copied environment, or login payload in `plasma.json(c)`. Clients do not start a
provider login, account reset, or profile import for harnesses.

## Availability and starting work

Before it exposes a provider as runnable, the server performs bounded version and CLI-surface checks: Codex app-server
JSON-RPC initialization, or Claude Code `--help` output containing the required stream-JSON flags. A `ready` result
includes the normalized observed version and preserves those redacted facts with each admitted launch. Each currently
qualified adapter records `interaction-response`: Codex verified the JSON-RPC initialization entrypoint, and Claude
Code exposed the `--permission-prompt-tool` switch used by Plasma's owned command. That label means the
version-qualified adapter contract can route a response after a real provider request arrives. No bounded probe creates,
receives, or answers a provider interaction, and it does not preflight provider authentication or model access. Neither
provider currently advertises conversation resume, text steer, or worker observation. A future capability appears only
after its own bounded, side-effect-free qualification.

| Provider | Admitted adapter capability | Why it is qualified | Not advertised yet |
| --- | --- | --- | --- |
| Codex | `interaction-response` | The bounded app-server initialization verifies the owned adapter's JSON-RPC entrypoint, without creating a provider interaction. | `conversation-resume`, `steer`, `worker-observation` |
| Claude Code | `interaction-response` | The bounded help check confirms the required stream-JSON and `--permission-prompt-tool` command surface used by the owned adapter. | `conversation-resume`, `steer`, `worker-observation` |

Server-owned operations remain distinct from provider protocol capabilities: current readiness authorizes a future
launch, and an already-admitted active launch can always be interrupted by the server. Provider controls such as steer
and interaction response require that launch's admitted evidence; a later configuration reload or readiness failure
does not revoke server ownership of the already-running child.

| State | Meaning |
| --- | --- |
| `ready` | The server verified a versioned supported protocol surface; authentication remains `not-preflighted`. |
| `unavailable` | The harness or provider is disabled. |
| `configuration-required` | Server launch configuration is incomplete or has an invalid profile reference. |
| `missing` | The server cannot locate its selected executable. |
| `unusable` | A bounded probe could not start, finish, or produce usable output. |
| `incompatible` | The installed CLI does not expose the protocol Plasma implements. |
| `authentication-required` | An adapter or runtime reports unavailable server-local authentication; the base readiness probe does not authenticate or validate model access. |

The desktop GUI ([superaligned-to/plasma-gui](https://github.com/superaligned-to/plasma-gui)) uses the public server contract. Capability and public-configuration reads resolve against the
selected directory, and creation uses that same supplied directory for admission and launch ownership. The GUI
discovers harness sessions from the server, including work created from another supported client. It has no local
Codex or Claude fallback.

Harness selection and creation are not part of the Rust TUI v1. The Rust client has no harness readiness view and
no `/codex` or `/claude` action, and it does not reconcile a harness snapshot or replay cursor. Use the desktop GUI, or call
the server contract directly with `plasma api`.

Older desktop-only Codex or Claude records are preserved as legacy history. They can be inspected, but their previous
process, profile, credentials, and resume identifiers are not adopted or restarted by the server.

## Durable state and recovery

The server records the harness binding, launches, admitted input, dispatch outcome, transcript, interactions, provider
work, and terminal facts. Clients reconcile from an ordered snapshot and durable log cursor; live events improve latency
but are not the source of truth after a reconnect.

An interrupted or ambiguous provider delivery is deliberately conservative. On server startup, unfinished launches are
marked `recovery-required`; Plasma does not silently resend their input. Automatic recovery is not available until a
provider-specific reconciler can prove that the old contained process exited and that resuming the known conversation is
safe. Treat this state as an operator review point and start new work deliberately rather than assuming a completed or
replayed turn.

Deleting a server-backed harness session is also a server operation. Plasma first stops and reaps the process it
owns, then removes the durable session; if it cannot establish that safe state, deletion fails and the session remains
visible. Closing or detaching a client view does not transfer ownership or delete the server session.

## Opt-in real CLI lane

Normal tests use controlled provider fixtures and do not invoke Codex or Claude Code. The real CLI lane is intentionally
separate, creates a short provider turn that can consume provider quota, and is not included in the default test suite
or CI. It accepts exactly one provider and requires an explicit `PLASMA_HARNESS_REAL_CLI=1` flag.

Prepare two disposable, absolute directories before running it:

1. A provider profile template that was authenticated solely for this test by the provider's normal tooling. Do not copy
   your everyday `~/.codex` or `~/.claude` profile into it. Put a file named
   `.plasma-harness-real-cli-profile` in that directory whose contents are `plasma-harness-real-cli`.
2. A dedicated scratch project directory for this test. Put a file named `.plasma-harness-real-cli-scratch` in it
   with the same contents. The test creates and removes one run directory below it.

The runner copies the marked profile template into an operating-system temporary directory, replaces `HOME`, XDG, and
Windows app-data roots with fresh temporary locations, passes only the copied `CODEX_HOME` or `CLAUDE_CONFIG_DIR`, and
attempts to remove both temporary directories after the test. A cleanup failure exits nonzero with the same redacted
error as other unsafe setup failures. It filters ambient provider/token variables and does not itself print the profile
or executable path during a normal run. It also gives the provider turn a bounded timeout (120 seconds by default;
`PLASMA_HARNESS_REAL_CLI_TIMEOUT_MS` accepts 30000 through 300000).

From `packages/core`, set the provider, absolute executable, marked profile template, and marked scratch project:

```sh
export PLASMA_HARNESS_REAL_CLI=1
export PLASMA_HARNESS_REAL_CLI_PROVIDER=codex # or claude
export PLASMA_HARNESS_REAL_CLI_EXECUTABLE="/absolute/path/to/codex"
export PLASMA_HARNESS_REAL_CLI_PROFILE_TEMPLATE="/absolute/path/to/disposable-codex-profile"
export PLASMA_HARNESS_REAL_CLI_PROJECT="/absolute/path/to/empty-harness-scratch"
bun run test:harness:real-cli
```

On PowerShell, use `$env:NAME = "value"` for the same variables. The runner rejects missing or relative paths, an
unmarked profile or scratch project, an unmarked provider choice, and a missing explicit opt-in before it starts a
provider. Do not run this lane from the repository or a project containing work you care about.
