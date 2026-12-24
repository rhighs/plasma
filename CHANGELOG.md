# Changelog

All notable changes to Plasma. Generated from conventional commits with `git cliff -o CHANGELOG.md`.

## [0.6.0] - 2026-12-24

### Features

- **kernel:** Show subagent model prices and run stats, add agent stop, recover from too-long and refused replies
- **kernel:** Warn subagents in the state line when 20 steps remain
- **store:** Journal catalog changes instead of rewriting index.json per append
- **provider:** Fill in missing model prices from OpenRouter discovery
- **mcp:** Pass opt-in server instructions and read resource links
- **acp:** Accept image prompt blocks
- **mcp:** Log in with a configured OAuth client, scopes and issuer check
- **gateway:** Accept system entries and images and replay reasoning
- **provider:** Estimate cost for current Claude, OpenAI and Gemini models
- **provider:** Show the error type of a rejected request and log its message
- **tui:** Show compaction, the turn's own clock and what a turn waits for
- **mcp:** Refresh an open /mcp list when a server connects, fails or logs in
- **tui:** Show command, exit code and error line of failed calls while folded
- **tui:** Rest the orb after 10 s and add a motion setting
- **acp:** Serve ACP v1 clients next to v2

### Fixes

- **kernel:** Keep subagent todo writes scoped and reset their open steps when they end
- **tui:** Stop spinning todo steps whose owner is not running
- **kernel:** Report plan limits with reset times, hold calls behind blocking questions, and bound subagent git calls
- **provider:** Read top-level cache_creation_input_tokens on openai-chat
- **provider:** Round-trip signed thinking blocks on openai-chat
- **kernel:** Jitter retry backoff so parallel agents do not retry in lockstep
- **kernel:** Send Claude runtime state as its own trailing message to keep the cache prefix stable
- **kernel:** Frame anthropic state message and strip echoed state tag from replies
- **mcp:** Send tool result images to anthropic and openai chat
- **google:** Explain Ultra client setup and test the login flow
- **sandbox:** Restore Unix sandbox builds, clippy checks, and git test isolation
- **store:** Keep stream_seq unique after a crashed or failed append
- **kernel:** Give parallel subagents unique names
- **sandbox:** Stop leftover background processes instead of killing the container
- **tools:** Use a fixed shell drain deadline and a Windows kill-on-close job
- **cli:** Continue archived runs, drop orphan worktrees, reject typo help
- **config:** Write config through symlinks instead of replacing them
- **tui:** Keep the reading row when content below shrinks or width changes
- **tui:** Complete arguments and mentions over the whole token
- **cli:** Reject model without provider slash and fail doctor on model or auth errors
- **integrations:** Keep running tools on clean end_turn and warn on max_tokens/refusal
- **tui:** Reject failed prompt submits instead of hanging on checking delivery
- **provider:** Send tool-result images on Responses, Gemini and Google wires
- **gateway:** Keep queued tool args and late signatures in Anthropic streams
- **tui:** Drop completed goal badge from the footer
- **mcp:** Cap the discover probe and stop stdio servers gracefully
- **tools:** Record non-UTF-8 write overwrites as bytes and reject read limit 0
- **kernel:** Count failed and compaction steps in subagent and live cost
- **tui:** Keep the saved draft while editing recalled history
- **provider:** Treat Gemini API-key quota 429s as plan limits and honour retryDelay
- **gateway:** Keep idle streams alive and map upstream auth failures to 502
- **mcp:** Survive tool-name collisions and oversized stdio lines
- **store:** Refresh shared reader when another process writes the store
- **kernel:** Allow repeat overflow compaction and give compaction its own step
- **tui:** Keep container prefix on nested rules and intern link urls
- **kernel:** Tell the user when attachments or AGENTS.md are dropped
- **kernel:** Compact on Anthropic context-window-exceeded instead of continuing
- **store:** Scan unloaded sessions for tree and question queries
- **tui:** Warn on truncated pastes and invalid keybindings
- **provider:** Split id-less chat tool calls that share an index
- **store:** Page transcript by stream_seq without sorting the session
- **acp:** Report refusals, keep command attachments, replay /compact
- **mcp:** Reconnect servers after session expiry, crashes and dropped GET streams
- **acp:** Detach only after delete succeeds and drain close off the request loop
- **tools:** Search named large files, refuse pipes and bound diff time
- **tui:** Keep streamed list indentation and hold partial markers
- **store:** Keep events and messages whose ids repeat across sessions
- **kernel:** Keep ids and worktrees of separate processes apart
- **kernel:** Show uncommitted work in the worktree review command
- **store:** Survive damaged files and failed index writes without scanning on every append
- **kernel:** Open past unreadable sessions and show store warnings
- **kernel:** Stop scanning session logs in tree lists
- **kernel:** Keep the lead's todo steps when a subagent clears its own
- **kernel:** Skip idle sessions before probing their locks at startup
- **kernel:** Keep a symlinked config.toml and its comments on /connect custom
- **sandbox:** Export past ignored links and nested repositories
- **sandbox:** Discard records whose container is gone
- **kernel:** Keep the state line in history so earlier messages never change
- **kernel:** Keep Claude sessions going after prompt changes and context overflow
- **provider:** Cache OpenAI prompts and replay all reasoning and phase
- **provider:** Cache Claude, replay reasoning and report the real cost on OpenRouter
- **kernel:** Keep clearing old tool results for Claude on OpenRouter
- **provider:** Let any stream event reset the idle timeout and report Claude thinking tokens
- **provider:** Correct model limits and efforts and list every OpenCode chat model
- **gateway:** Apply stop sequences and pass on retry-after
- **protocol:** Show local call errors without HTTP wording
- **mcp:** Accept 2024-11-05, name resource reads and wait for slow or reconnecting servers
- **acp:** Leave archived sessions out of session/list
- **acp:** Catch up from the store when the client or model stream bursts
- **cli:** Finish run and ask with the full text after a stream reset
- **tui:** Run MCP actions on their own queue so a slow login holds nothing else back
- **tui:** Name skill calls by skill and drop unregistered tool names
- **tui:** Keep the newest call in view when ctrl+o expands at the bottom
- **tui:** Show stored values in /settings and save only the changed preference
- **tui:** Show the same tool times and shell rows live and after a reload
- **tui:** Name a session as soon as its first prompt starts
- **mcp:** Resume a closed 2025 response stream instead of failing the call
- **tui:** Report a failed action in the session it belongs to
- **tui:** Keep the open session when another one finishes being created
- **tui:** Derive overlay loading and error states from the catalog
- **cli:** Stop on a closed stdout and report failed logout and ask
- **tui:** Keep the live row after a turn as a closing line
- **tui:** Keep one retry state and show each retry and failure once
- **tui:** Keep a failed compaction's reason when the history reloads

### Refactors

- **tui:** Drop legacy paste-placeholder text scan from the composer
- Remove the resumed task kind
- **kernel:** Drop the dead notify branch and share the queued prompt event
- **tui:** Read host CPU and RAM from the kernel sampler
- Remove subscription sign-in
- **tui:** Keep unchanged messages on a reload and drop history paging
- **tui:** Drop the unused composer delivery setting
- Remove functions only tests call
- **kernel:** Remove the event replay cursor nothing uses
- **protocol:** Make Client the Backend trait object
- **protocol:** Drop six backend calls used only by tests
- **kernel:** Remove the event replay cursor nothing uses
- **protocol:** Delete message types the kernel never sends
- **protocol:** Send attachments as paths and drop unused fields
- **protocol:** Drop the input and task calls used only by tests

### Documentation

- Name Superaligned instead of BFM as the example memory server (#17)
- **settings:** Recommend anthropic wire for Claude via gateways
- **google:** Drop unverified support claim
- Describe store recovery from damaged files
- Drop subscription sign-in
- **acp:** Describe v1 support and fix the Zed settings block
- Match the docs and run --help to the code

### Tests

- **kernel:** Wait on persisted events in flaky queue and restart tests
- Stop two tests from waiting out real delays
- **kernel:** Reject a dotted /connect custom name before any write

### Build and CI

- Remove GitHub Actions workflows

### Chores

- Prune stale CI workflow docs and dead store queue method
- **store:** Merge p488 unique stream_seq append fix
- **kernel:** Merge p492 unique subagent names fix
- **sandbox:** Merge p495 docker background process reap fix
- **tools:** Merge p496 shell drain job object fix
- **cli:** Merge p500 cli run and help fixes
- **config:** Merge p498 config write-through symlinks fix
- **kernel:** Merge p501 flaky kernel tests fix
- **tui:** Merge p506 scroll anchor fix
- **tui:** Merge p505 whole token completion
- **cli:** Merge p499 model slug and doctor exit
- **integrations:** Merge p520 plugin end_turn fixes
- **tui:** Merge p502 reject failed prompt submits
- **provider:** Merge p509 tool-result image wires
- **gateway:** Merge p525 anthropic stream tool signature fixes
- **tui:** Merge p80 hide completed goal badge
- **mcp:** Merge p514 discover probe cap and graceful stdio stop
- **tools:** Merge p497 fs write/read fixes
- **store:** Merge p153 store index journal
- Merge p493 subagent live cost totals into dec-audit-fixes
- **cli:** Remove update command and mmdflux mermaid rendering
- Merge feat/p324-remove-update-mmdflux into dec-audit-fixes
- **tui:** Merge p503 keep history draft
- **provider:** Merge p510 gemini quota plan limit
- **gateway:** Merge p524 responses keepalive and upstream auth
- Merge feat/p515-mcp-collision-oversize-lines into dec-audit-fixes
- **store:** Merge p489 shared reader index refresh
- **kernel:** Merge p494 overflow compaction own step
- Merge feat/p507-rule-prefix-linear-links into dec-audit-fixes
- **tui:** Merge p508 drop legacy paste placeholders
- Merge feat/p307-discovered-openrouter-pricing into dec-audit-fixes
- Merge feat/p480-attachment-drop-notices into dec-audit-fixes
- Merge feat/p511-anthropic-overflow-compaction into dec-audit-fixes
- Merge feat/p490-lazy-tree-question-scan into dec-audit-fixes
- Merge feat/p504-paste-keybind-warnings into dec-audit-fixes
- Merge feat/p512-split-idless-chat-calls into dec-audit-fixes
- Merge feat/p491-transcript-seq-paging into dec-audit-fixes
- Merge feat/p516-mcp-instructions-resource-links into dec-audit-fixes
- Merge feat/p518-acp-refusal-attachments-compact into dec-audit-fixes
- Merge feat/p513-mcp-reconnect-on-expiry into dec-audit-fixes
- Merge feat/p519-acp-safe-close-delete into dec-audit-fixes
- Merge feat/p521-acp-image-prompts into dec-audit-fixes
- Merge p535-tool-limits
- Merge p571-stream-lists
- Merge p607-slow-tests
- Merge p527-worktree-ids
- Merge p531-store-index
- Merge p599-resumed-sessions
- Merge p536-kernel-cleanup
- Merge p542-config-writer
- Merge p547-drop-subscriptions
- Merge p532-sandbox-export
- Merge p590-mcp-oauth
- Merge p543-append-state
- Merge p544-stable-prefix
- Merge p610-openai-caching
- Merge p608-openrouter-replay
- Merge p587-gateway-content
- Merge p546-thinking-timeout
- Merge p549-model-tables
- Merge p594-gateway-options
- Merge p553-direct-costs
- Merge p550-error-text
- Merge p585-mcp-compat
- Merge p584-acp-lag
- Merge p574-turn-status
- Merge p557-mcp-queue
- Merge p576-tool-rows
- Merge p559-settings-truth
- Merge p558-replay-parity
- Merge p579-calm-motion
- Merge p561-session-titles
- Merge p589-mcp-resume
- Merge p562-session-flow
- Merge p583-acp-v1
- Merge p597-cli-output
- Merge p564-history-paging
- Merge p609-steady-rows
- Merge p604-dead-code
- Merge p601-client-trait
- Merge p580-retry-state
- Merge p606-docs-truth

## [0.5.0] - 2026-12-12

### Features

- **tui:** Draw mermaid fences as text diagrams
- **gateway:** Add plasma serve local model gateway
- **tui:** Compact wide mermaid sequence diagrams with legend
- **tui:** Add mouse wheel scrolling and drag selection
- **install:** Ship prebuilt Android binaries and Termux installer
- **provider:** Add Google AI Ultra plan sign-in and Interactions wire

### Fixes

- **mcp:** Avoid stalling shutdown on hanging HTTP close or discovery
- **tui:** Restyle injection and skill rows and cap long shell commands

### Documentation

- **readme:** Add terminal cinema recordings for plasma modalities
- **readme:** Refresh terminal cinema GIFs with current 2026 models
- **readme:** Cut marketing copy and keep technical reference concise

### Build and CI

- **release:** Build both Darwin targets on one macOS runner

### Chores

- **script:** Remove tui-drive, sandbox-smoke and helper wrappers
- **lint:** Run ast-grep directly without custom comment script
- **deps:** Update yanked serde 1.0.229 in Cargo.lock
- **release:** V0.5.0

## [0.4.0] - 2026-12-08

### Features

- **sandbox:** Run tools in private Docker workspaces and size the agent panel
- **tui:** Open saved sessions with /resume
- **sandbox:** Shorten prompts and show the image while working
- **sandbox:** Share host settings and run delegated tools in Docker
- **kernel:** Let host sessions delegate to disposable Docker workers
- **integrations:** Add opt-in Neovim and VS Code editor plugins
- **provider:** Add native Gemini API wire and latest Gemini models
- **integrations:** Upgrade VS Code and Neovim UI, state, motion, and embeddedness
- **sandbox:** Discard temporary workspaces on exit
- **sandbox:** Enable networking and configured MCP by default
- **kernel:** Add per-environment resource governor and /settings controls
- **tui:** Rank shorter names first in fuzzy search and match notes after names

### Fixes

- **tasks:** Settle stopped shells, queued children and expired questions
- **kernel:** Resolve discovered models for subagents
- **provider:** Render visible OpenCode reasoning objects
- **sandbox:** Start an empty workspace from home
- **sandbox:** Allow scratch workspaces outside repositories
- **tui:** Avoid reserving blank history on welcome resize
- **tools:** Match single-file glob roots by name
- **tui:** Make older sessions searchable in the resume picker
- **monitor:** Release the job lock when a check finishes
- Release sandbox locks and keep settled terminal history intact
- **windows:** Handle native paths, shells and process cleanup
- **windows:** Pass git plain paths and quote skill args natively
- **script:** Fail closed on cargo graph errors
- **acp:** Require confirmed session close drain
- **acp:** Drop unused stop reason import
- **cli:** Preflight JSON schema declarations
- **acp:** Reject unsupported additional workspace roots
- **acp:** Reject client MCP configuration
- **tests:** Keep browser launches out of user sessions
- **tests:** Remove unnecessary CLI build
- **kernel:** Retain references to worktrees that fail cleanup
- **tui:** Retry shell log reads after errors
- **store:** Protect legacy SQLite history
- **store:** Resume legacy log migration safely
- **monitor:** Stop scheduled checks before waiting for cleanup
- **plasma-mcp:** Gate fake test server
- **kernel:** Simplify checked worktree removal
- **acp:** Avoid waiting for a turn that already sent idle
- **sandbox:** Expose layered MCP discovery to the CLI
- **kernel:** Harden resource governor, daemon limits, and queue events
- **cli:** Streamline sandbox prompts, output formatting, and cancellation
- **tui:** Surface queued shell status and polish settings and sandbox chrome
- Preserve unanswered questions across interruptions and restarts
- **core:** Tighten store, provider, tools, mcp and acp edge cases
- **tui:** Stream inline markdown progressively, fix security and prune dead ui
- **cli:** Harden config, update, run and login edge cases and isolate tests

### Refactors

- **cli:** Simplify schema preflight conditions
- **kernel:** Unify host metrics, harden tools and dedupe replay tests
- Remove monitors, mcpimport, harness-optimizer and legacy store fallback

### Documentation

- **readme:** Show tool calls and parallel work in terminal recordings
- Remove subscription references from readme
- **acp:** Show how to run Plasma in T3 Code
- Keep the Plasma pitch short and show still screenshots
- Remove terminal recordings and their README previews
- **provider:** Correct discovery and reasoning details
- **cli:** Clarify run json terminal event
- **termux:** Explain manual Android verification
- **install:** Clarify Linux and uninstall paths
- **tui-drive:** Document end-to-end suite coverage and cadence
- Retain command-login API for compatibility
- **acp:** Describe session MCP support accurately

### Tests

- **sandbox:** Propagate errors from private store fixtures
- **tui:** Exercise current tool, overlay and agent rows
- **ci:** Run both Docker sandbox checks on Linux
- Check release versions and isolate sandbox smoke permissions
- **tui:** Exercise current rendering and preserve history checks
- **sandbox:** Match complete wrapped diagnostics
- **windows:** Quote a double-quoted skill path natively
- **tui:** Verify each child spinner animates
- **tui:** Verify the light palette in terminal replay
- **sandbox:** Verify binary diff patch reconstruction
- Align inline history wheel check
- Keep history check free of inline commentary
- **cli:** Cover unsupported schema keywords before a turn
- Use the read-only reader and place shell tests last
- **store:** Keep migration reader binding immutable
- **kernel:** Verify preserved worktree branch by ref
- **store:** Exercise a complete legacy JSONL record

### Build and CI

- Verify Debian packages, Windows and Android before release
- Trim duplicate dependency features
- **cli:** Watch only Git paths that affect the version

### Chores

- **repo:** Point release and installation links to superaligned-to
- **ci:** Deny clippy warnings
- **integration:** Merge main and preserve provider discovery guidance
- **repo:** Prune dead editor mcp, clean harness scripts and sync docs
- **repo:** Update repository references to rhighs/plasma
- **deps:** Update serde_json to 1.0.157
- **release:** V0.4.0

## [0.3.1] - 2026-12-03

### Fixes

- **mcp:** Preserve startup errors when the server exits

### Tests

- **kernel:** Wait for turn teardown before checking duplicate admission

### Chores

- **release:** V0.3.1

## [0.3.0] - 2026-12-03

### Features

- Support Termux on Android
- **tui:** Blink a full-block composer cursor
- **skills:** Replace capsules with skill folders
- **tui:** Render structured transcript cards
- **tui:** Attach existing sessions as resumed subagents
- Add prompt suggestions and runtime diagnostics
- **agents:** Use saved slugs in the TUI
- **plasma:** Add native Cascade and streamline interactive sessions
- **cli:** Derive the dev version from the repository
- **cli:** Add plasma update
- **tui:** Show subagent trees in the session switcher
- **tui:** Show a turn starting at once and run shell commands in the background
- **provider:** Learn reasoning levels from a gateway's model group info
- **tui:** Show short-lived notices above the status bar and clear resolved retries
- **cli:** Add plasma profile for local latency measurements
- **tui:** Recover unsent drafts
- **tui:** /inspect tools tab and session_inspect agent tool
- **usage:** Merge usage-wave branch
- **tui:** Run selected slash commands and retry sessions from the picker
- **kernel:** Load skills like Claude Code and drop project approval
- **server:** List plugin skills, aliases and argument hints
- **tui:** Complete plugin and bare skill names and hide model-only skills
- **tui:** Reload the slash-command list when /skills opens
- **tui:** Jump from a search hit, mark hits and return to the reading position
- **tui:** Add /quiet to hide successful task notes while approvals and failures stay
- **kernel:** Record a shell timeout, a cancel and a background launch as typed facts
- **tui:** Show typed tool facts on call rows and add /copy-command
- **kernel:** Cap concurrent subagents with agents.max_concurrent
- **tui:** Stop a subagent with x and all with X in the agents panel
- **kernel:** Warn agents and the status line when disk or memory runs low
- **cli:** Structured plasma --help
- **tui:** Complete slash arguments and tolerate command typos
- **workflow:** Isolate agent() calls in git worktrees
- **workflow:** Cascade keyword opts a turn in to model-written workflows
- **tui:** Rainbow cascade keyword, workflow ask, run row and notes
- **tui:** Show a home with the state of Plasma above a focused composer
- **platform:** Build and run on Windows
- **install:** Sign binaries with a stable identity on macOS
- **compaction:** Set the auto-compaction fill from config and /settings
- **tui:** Add /copy for the whole transcript
- **kernel:** Persist questions and route answers by id
- **tui:** Add the question inbox
- **provider:** Send OpenAI models to /responses by default on chat cells
- **config:** Add [providers.<name>] tables in user config.toml
- **config:** Fold existing cells/ into config.toml on start
- **server:** Add provider admin API writing config.toml
- **tui:** Integrate TUI polish, resize safety, scoped rules, and local memory
- **tui:** Retune palette, add command prompt and team roles, widen prose to 120 cols
- **provider:** Add native Gemini generateContent wire and switch gemini preset to it
- **kernel:** Add team board, named agents, model tiers and worktree isolation
- **tui:** Render board tool calls as one-line posts and reads
- **image:** Generate images via OpenAI and Gemini with an image tool
- **tui:** Add multi-agent todo checklist, shimmering activity strip, and clean inline landing
- **tui:** Merge origin/main, structure tables with fixed columns, and anchor welcome at top
- **tui:** Overhaul transcript layout and add plasma orb
- **connect:** Add Anthropic OAuth, provider presets, and interactive /connect forms
- **tui:** Anchor background commands and add plasma update
- **tui:** Use pulsing dot transcript icons and clean 3D plasma orb
- **tui,cli:** Default yolo permission mode, clean TUI copy, upgrade dialogs
- **tui:** Shimmer all ongoing states and keep inline scrollback step separation
- **tui:** Improve mobile, narrow-width, and Termux layout
- **tui:** Animate top orb, add bg shell viewer, fix streaming clip, and restore resource monitor
- **tui:** Show active model on each subagent panel row
- **kernel:** Add per-turn runtime stats, live model switching, and self-compaction
- **cli:** Add ask --mcp opt-in and reject removed legacy config keys
- **acp:** Implement Agent Client Protocol v2 server and plasma acp
- **tui:** Overhaul tasks overlay, navigation, todo persistence, and shell viewer
- **monitor:** Deliver persistent checks to the owning session

### Fixes

- **store:** Lock with flock on Android, where std try_lock is unsupported
- **tui:** Keep two blank rows between the transcript and the composer
- **tui:** Drop the included-in-step label and confirm every copy
- **tui:** Stale workflow reads no longer revive a finished run
- **tui:** Aclp recent and long strips say what they leave out
- **tui:** Subagent cards anchor only to their spawning call
- **cli:** Force stop only signals the pid that wrote the registration
- **provider:** Replay each Anthropic thinking block with its own signature
- **kernel:** Bound ACLP context once per boundary and record exactly what is injected
- **kernel:** Tell ACLP input.submitted hooks when the input is synthetic
- **kernel:** Count an ACLP notification delivered only when its endpoint accepts it
- **tui:** Pause caret blink when unfocused and drop the You prompt label
- Finish Plasma transcript, prompt history and service handoff
- **skills:** Enforce project approval boundaries
- **kernel:** Resume turns a restart interrupted
- **cli:** Run the macOS service as a LaunchDaemon so it starts at boot
- **cli:** Let the TUI follow a restarted server through the registration file
- **tui:** Keep a way back when a session list opens a run
- **tui:** Keep the agents list below the prompt
- **model:** Share model and effort choices across sessions
- **plasma:** Finish shared model selection and transcript navigation
- **tui:** Remove stale model selection comment
- **tui:** Retain agent titles alongside slugs
- **cli:** Keep detached server diagnostics structured
- **cli:** Raise the server open-file limit at startup
- **tui:** Stop refetching requests after a failed request read
- **server:** Read only usage events when totalling sessions
- **server:** Read only request events when listing open requests
- **tui:** Keep retryable background read failures out of the transcript
- **kernel:** Read recovery state through the event type index
- **kernel:** Check the cascade mark without reading session history
- **kernel:** Read task, workflow and admission state through the event index
- **cli:** Track git state in linked worktrees for the dev version
- **store:** Read input receipts through the event type index
- **store:** Push the input receipt request filter into sql
- **store:** Probe the type index for aggregate-of reads
- **tui:** Keep resumed session status visible
- **tui:** Show blocked children in mixed resume batches
- **tui:** Coalesce repeated task and workflow reads
- **kernel:** Keep store reads off async workers and resume subagents on restart
- **store:** Probe the type index for input receipts and restart recovery
- **store:** Wait briefly for a store lock held across a fork
- **kernel:** Read delivered prompts from the message projection on restart
- **tui:** Show a finished child's task outcome in the tasks overlay
- **tui:** Resend a prompt the server never received
- **protocol:** Say why a request got no response instead of echoing its url
- **tui:** Show no activity for an idle main session
- **model:** Remember defaults without changing other sessions
- **kernel:** Answer a resumed subagent's parent call
- **server:** Surface a message-less turn failure after a reload
- **kernel:** Retry a task notification the parent cannot queue yet
- **store:** Derive stamps and final text from projections
- **tui:** Show new output when the view is not caught up
- **tui:** Preserve live reply completion across history refresh
- **tui:** Make terminal teardown tolerate write failures
- **tui:** Avoid diagnostic log writes on successful turns
- **tui:** Keep terminal runs on tied snapshots
- **tui:** Show each resumed session once in the agents list
- **kernel:** Publish parallel tool results as each one settles
- **kernel:** Settle unfinished tool calls on recovery
- **kernel:** Settle orphaned child tasks
- **tui:** Show pending tool identity and honest elapsed time
- **kernel:** Answer a mentioned agent's call on restart and keep a settled task's status
- **usage:** Keep subagent token counts current and count output once
- **cli:** Replace a gone server while the TUI runs
- **kernel:** Let a subagent inherit its parent's allow-always grants
- **tui:** Keep retry feedback above the prompt and nest grouped calls
- **agent:** Turn focused searches into edits and preserve retry chrome
- **tui:** Clear manual retry feedback when the attempt resumes
- **tui:** Keep the goal confirmation compact
- **provider:** Report a stream cut inside its last frame as truncated
- **kernel:** Restart recovery ends unfinished tool parts as interrupted
- **cli:** Plasma serve lifts its soft open-file limit so concurrent agent shells start
- **kernel:** A turn records its end even when settling inputs fails
- **kernel:** Merge fix-kernel-bugs branch
- **cli:** Force stop only signals the pid that wrote the registration
- **provider:** Replay each Anthropic thinking block with its own signature
- **kernel:** Bound ACLP context once per boundary and record exactly what is injected
- **kernel:** Tell ACLP input.submitted hooks when the input is synthetic
- **kernel:** Count an ACLP notification delivered only when its endpoint accepts it
- **agent:** Merge fix-edge-bugs branch
- **tui:** Resync retained history after dropped or invalid SSE events
- **store:** Page equal-timestamp hook decisions newest first like messages
- **tui:** Log sanitized connection causes and a per-client id
- **workflow:** Skip stops one running agent and resolves it to null
- **workflow:** Restart one running agent as a new attempt through the native driver
- **sse:** Merge fix-proto-bugs branch
- **tui:** Merge origin/main inspect tools
- **tui:** Make terminal teardown tolerate write failures
- **tui:** Merge terminal-wave branch
- **tui:** Pin live agents and clarify transcript status
- **usage:** Keep subagent token counts current and count output once
- **tui:** Resync retained history after dropped or invalid SSE events
- **store:** Page equal-timestamp hook decisions newest first like messages
- **tui:** Log sanitized connection causes and a per-client id
- **workflow:** Skip stops one running agent and resolves it to null
- **workflow:** Restart one running agent as a new attempt through the native driver
- **kernel:** Restart recovery ends unfinished tool parts as interrupted
- **cli:** Plasma serve lifts its soft open-file limit so concurrent agent shells start
- **kernel:** A turn records its end even when settling inputs fails
- **tui:** Keep the goal confirmation compact
- **tui:** Clear stale retry notices when the session moves on
- **integration:** Reconcile the merged waves
- Report shell, provider and doctor outcomes accurately
- **models:** Refresh provider catalogs when opening the picker
- **models:** Coalesce overlapping picker refreshes
- **cli:** Block launchd migration on legacy agents
- **tui:** Keep agent activation tied to task identity
- **tui:** Render cleared task selection without a fallback
- **kernel:** Inherit parent routing for unknown child cells
- **tui:** Preserve draft ownership through late admission
- **tui:** Refresh attached swarm requests on reconnect
- **kernel:** Cancel detached shells during session deletion
- **kernel:** Keep child routing guidance within prompt budget
- **tui:** Preserve terminal workflow steps across tied reads
- **tui:** Clear only the rejected draft on retry
- **tui:** Preserve child usage across delayed snapshots
- **provider:** Limit gpt-5.2 pro reasoning to supported efforts
- **tui:** Reconcile uncertain input without resending on missing sessions
- **tui:** Skip routine execution diagnostics
- **tui:** Report event loss on open streams
- **server:** Preserve reasoning block identity across replay
- **protocol:** Discard oversized SSE frames through their boundary
- **tui:** Show prompt delivery intent without hiding suggestions
- **tui:** Reconcile completed tool history by call identity
- **protocol:** Count normalized line endings toward the SSE cap
- **kernel:** Record the spawning tool call on agent tasks
- **tui:** Settled subagent spawns no longer read as active work
- **catalog:** Correct gpt-5.4/5.5/5.6 context windows
- **provider:** Offer the reasoning levels GPT-5.4, 5.5 and 5.6 accept
- **tools:** Apply deny rules to each chained shell command
- **tools:** Apply ask rules to each chained shell command
- **tui:** Hold back answer keys typed ahead of a request
- **tui:** Keep typed-ahead text in the draft while a request is guarded
- **tui:** Apply live frames after a server restart
- **tui:** Retry failed session, message, task and queue reads
- **tools:** Look through shell wrappers when applying deny and ask rules
- **kernel:** Settle a task waiter that lags past its turn end
- **store:** Task results join the chunks of an output-limited answer
- **store:** Join a continued answer only to the chunk it continues
- **kernel:** Keep waiting for a task's turn when the lag check cannot read
- **kernel:** Keep rejected inputs out of model history
- **kernel:** Rerun carried inputs across restarts and settle unresumed ones
- **kernel:** Rerun a carried session once and open despite a corrupt input row
- **kernel:** Answer a restarted agent call with the task that spawned it
- **kernel:** Start no further calls of a step after an interrupt
- **kernel:** Deliver every task result in bounded notification batches
- **kernel:** Queue a failed notification batch once and flush workflow notes at once
- **kernel:** Give a bare plugin name to the first plugin part that has it
- **kernel:** Strip a plugin prefix from names without slicing by bytes
- **kernel:** Keep plugin agents when skills are turned off
- **kernel:** Bound the skill scan, quote arguments by context and clean hidden characters
- **kernel:** Fail closed for plugin agents, hook inline commands and fail a restarted expansion
- **tui:** Settle a skill row left loading when its session is idle
- **kernel:** Treat comments, $'...', eval and sh -c as tricky and quote paths
- **kernel:** Scan personal skills first and deny whole tools for scoped disallowedTools
- **kernel:** Bound the pool of read connections
- **server:** Back off after accept errors and bound blocking reads
- **kernel:** End a turn that fails before it starts
- **kernel:** Read once from a new reader before it serves a read
- **kernel:** Hand the worker over while a read waits for a reader
- **server:** Keep a read slot until its read ends
- **kernel:** Settle waiters of unrecorded turns, skip rejected prompts
- **aclp:** Report notification queue overflow and keep failures of different methods apart
- **tui:** Say who hid or cut an injection and how many decisions /aclp recent leaves out
- **tui:** Log sanitized SSE failure causes instead of error text
- **trace:** Record measured tool elapsed time instead of result gaps
- **store:** Load model history from the latest compaction checkpoint
- **provider:** Retry 408, 409, 504 and 52x and mid-stream server errors, not builder errors
- **provider:** Ignore an empty API key env var so the saved credential resolves
- **provider:** Report a chat stream that ends in [DONE] without a finish reason as truncated
- **provider:** Give gpt-5 chat-latest, gpt-oss and Claude 4.0/4.1 models their own limits
- **provider:** Replay a chat tool call's extra_content so Gemini 3 tool loops continue
- **provider:** Send every earlier reasoning back to DeepSeek thinking mode with tools
- **store:** Keep the data dir, database and task logs private to the user
- **cli:** Reset the terminal when the TUI is killed
- **tools:** Stop reading shell output shortly after the shell exits
- **mcp:** Give each OAuth redirect connection a read timeout
- **mcp:** Adopt the tokens another process refreshed first
- **cli:** Start another server when the first exits on a store still in use
- **cli:** Confirm the executable of a pid before a forced stop
- **cli:** Resolve service XDG dirs once and log under the resolved data dir
- **tools:** Stream grep candidates and stop walking at the result cap
- **mcp:** Reject trailing-underscore server names and validate at start and apply
- **cli:** Name the installed plasma-tui when a lone copy cannot find one
- **cli:** Show measured latency and the failure reason on the doctor server line
- **tui:** Expand tabs in highlighted and plain code blocks
- **tui:** Move and delete the composer by grapheme cluster
- **tui:** Count the retry notice down and show it in the activity row
- **tui:** Explain a shell command submitted before any session exists
- **tui:** Drop the connection lost line once the stream is back
- **tui:** Join tool runs once per transcript change, not once per frame
- **tui:** Key the render cache on whether a block is complete
- **tui:** Hold inline blocks for a pending prompt without cloning them per frame
- **tui:** Escape leaves a focused agent panel instead of interrupting the run
- **tui:** Keep the first prompt when its session create fails
- **tui:** Apply --continue on the first connect only
- **tui:** Release the history holds when a prompt is submitted
- **kernel:** Do not rerun an interrupted user shell or compaction as a model turn
- **kernel:** Rerun a restarted task whose crash came before its child turn started
- **kernel:** Launch a model background shell only while its session lives
- **kernel:** Drop a subagent's per-session state when its turn ends or it is deleted
- **kernel:** Restart a tool's running state when its permission is granted
- **kernel:** Keep a failed skill command's output out of the public turn failure
- **kernel:** Keep a tool call's provider extra when its permission restarts it
- **tui:** Place a consumed steer and the shell echo before their results
- **tui:** Esc in a running child session goes back, /interrupt stops it
- **tui:** Restore a failed reply to a child session's request in its own session
- **tui:** A terminal workflow step wins a same-millisecond running task
- **tui:** Label the agents panel in and out columns by what they count
- **server:** Read only queued prompts when a prompt retry is a duplicate
- **store:** Page turn failures without a message as rows of their own
- **protocol:** Time out an event stream request that gets no response
- **server:** Read the event stream and workflow runs off the runtime workers
- **server:** Read only running sessions and the newest workflow runs for the global lists
- **kernel:** Look tasks up by id and list resumed tasks without decoding every task event
- **server:** Send a running tool's output at most every 100 ms
- **server:** Close the connection of an event stream client that stops reading
- **store:** Reject a newer schema before setting any pragma
- **kernel:** Wake a child's waiter from the store thread, not a bus receiver
- **workflow:** Reject a non-string model or effort in agent()
- **tui:** Show no delivery title for the default steer mode
- **tui:** Show the subagents list below the composer
- **tui:** Truncate the pending hint with an ellipsis
- **tui:** Drop stop question when a permission request arrives
- **tui:** Keep agent hotkeys off a non-empty draft
- **tui:** Search the blocks the view draws so grouped runs jump
- **kernel:** Skip a cancelled task's slot and untrack unsaved tasks
- **kernel:** Keep a retry queued across a second restart
- **kernel:** Follow a resumed task after a restart without a slot or note
- **kernel:** Order task snapshots so a late detach cannot undo a settle
- **kernel:** Skip symlinked skill files
- **tools:** See through ANSI-C quotes and case in command names
- **server:** Reject zero and cap huge message page limits
- **store:** Hide deleted sessions' runs and backfill rejected inputs
- **provider:** Do not retry a 429 for an exhausted quota
- **mcp:** Ignore login callbacks with the wrong state
- **kernel:** Skip workflow tasks when renotifying after a restart
- **kernel:** Keep unwritten steer jobs queued after a failed write
- **kernel:** Count usage from failed attempts in a retried step
- **cli:** Bound the server stop and keep its registration until it exits
- **tui:** Say the server is not running when no registration exists
- **provider:** Yield queued usage before a same-chunk stream error
- **server:** Bound directory walks against a blocked open()
- **tui:** Re-exec the client when the server restarts as another build
- **kernel:** Make the resource check free, survive restarts and require units
- **tui:** Show each question once in the form and drop the answered notice
- **effort:** Rank ultra above max so gateway-listed ultra resolves and clamps
- **workflow:** Bound script_path, hash the ask subject, keep mentions and deliver run notes durably
- **stems:** Keep quotes in values, validate models, record failed starts, delete broken stems
- **kernel:** Describe worktree isolation as shipped in cascade guide
- **stems:** Keep overdue runs across edits and cap concurrent runs
- **kernel:** Update tests for enum parameters
- **tui:** Satisfy clippy and keep the run cost non-negative
- **tui:** Open the workflow run from its row, not from enter
- **tui:** Draw search hits in the terminal foreground, not a warning hue
- **tui:** Lowercase notices, name the retry state, clear session-not-found on reconnect
- **tui:** Show the question text in a single-question form
- **kernel:** Stop models polling background shells with sleep
- **tools:** Prune ~/Library from walks that start at home or above
- **tools:** Match a symlinked home when pruning Library
- **tools:** Resolve symlinks before pruning Library
- **cli:** Read login keys without echo and resolve Windows MCP shims
- **tui:** Open a new conversation by default; home only on /home
- **tui:** Draw no home lines unless the home is shown
- **tui:** Keep the picked cell when models share an id
- **tui:** Hide task ids and data paths from the transcript
- **kernel:** Run a shell command even when the model also sends wait
- **provider:** Report openai cache writes apart from uncached input
- **provider:** Treat anthropic context-window stop as truncation
- **provider:** Pin anthropic-version 2026-10-21
- **provider:** Read reasoning levels from xai and deepseek model lists
- **provider:** Send the new anthropic-version only to anthropic.com
- **questions:** Confirm blocking dismiss, keep stale questions stale, cap atomically
- **protocol:** Mark hidden reasoning parts in history
- **tui:** Bold rather than underline the hovered row
- **provider:** Let a model take the other OpenAI wire so a gateway returns its reasoning
- **tui:** Return Enter to the composer when typing
- **store:** Scan session logs in read-only reader when index.json is absent
- **tui:** Stabilize the inline viewport
- **provider:** Harden KV cache stability, provider APIs, and Rust guideline compliance
- **plasma-store:** Harden event push, lazy sync, locks, and turn failure order
- **plasma-cli:** Gate project skills and MCP trust, harden CLI flags, update, and config set
- **provider:** Harden OAuth, config editing, wire adapters, and SSE streaming
- **plasma-tools:** Harden permissions, web/search bounds, fs edits, and shell streaming
- **plasma-tui-core:** Harden state cleanup, bounds, sanitization, and inline grouping
- **plasma-mcp:** Harden OAuth discovery, bound stream buffers, and fix task/stdio leaks
- **kernel:** Harden skill trust, confinement, task/board races and transcript views
- **kernel,store:** Wire lazy has_in lookup and track task.notified in SessionTracker
- **plasma-tui:** Fix ssh rendering, drop mouse capture, refine tools, agents and input
- **tui:** Start inline layout at top, drop footer meters, animate running calls
- **provider:** Bound SSE stream idle timeout by delta progress
- **tui:** Surface retrying/stalled subagents and deduplicate session breadcrumbs
- **kernel:** Bound subagent timeouts, cap runaway loops, and reap nested tasks
- **tools,kernel:** Refuse writes outside a worktree subagent directory
- **tui:** Make Esc atomic to interrupt and allow Down into agents with a draft
- **mcp,cli:** Harden dead/slow MCP servers and prevent login subprocess leaks
- **tui:** Use unified circle spinner for running background shells
- **tui:** Show streaming shell commands immediately and speed up long-session rendering
- **kernel:** Raise open-file limit, confine shell cwd, bound first MCP wait, and test child reaping
- **tui:** Keep full transcript, pin inline prompt, and show pretty MCP input on expand
- **tui:** Restore inline tool grouping and fix scrollback, keys, and terminals
- **platform:** Improve Windows, Termux, Linux, and store compatibility
- **backend:** Resolve kernel, store, provider, mcp, tools, and cli bugs
- **acp:** Harden ACP v2 session lifecycle, subagents, and protocol handling
- **tui:** Fix composer, inline resize, overlays, diff notice, and cleanup
- **tasks:** Harden background shells, subagents, notifications, and recovery
- **kernel:** Harden shell timeouts, task lifecycles, notifications, and store eviction
- **tui:** Fix task controls, session trail, checklist sync, and prune dead code
- **acp:** Harden v2 replay, task linkage, exit parsing, and CLI model/update flows
- **install:** Return zero from empty cleanup trap in install.sh
- Harden runtime, strip all comments, and enforce comment linters
- **tui:** Preserve history through resizes and hide settled tasks
- **plasma:** Correct session delivery, editor replay and terminal behavior

### Performance

- **store:** Add tail reads for recent tool parts, delivered inputs and later messages
- **kernel:** Stop re-decoding the whole session several times per step
- **cli:** Poll for a starting server every 10 ms
- **tui:** Draw a stream message at once after a quiet gap
- **cli:** Profile the session switch page on a 5000-message history
- **store:** Page the transcript from an index instead of ranking the session
- **store:** Per-session lazy JSONL, drop openapi.json, optimize release
- **tui:** Buffer synchronized frames into one atomic write
- **mcp:** Lazy-connect MCP servers on demand instead of at Kernel::open
- **kernel:** Make Kernel::open recovery O(1) using index flags
- **tui:** Remove blocking tmux, probe, and syntax loads on startup
- **tui:** Prioritize input, coalesce bursts, and skip non-interactive hover redraws
- **tui:** Remove system_stats subprocess loop and per-frame redundant work
- **build:** Shrink release binary and deduplicate workspace dependencies

### Refactors

- Remove unused helpers
- **tui:** List each slash command once
- **agent:** Remove agent modes, keep one agent with optional types
- **tools:** Pass the walk deadline instead of a global
- **kernel:** Replace bool params with enums, document and expect lints
- **tui:** One key-hint builder and theme separators in overlays, rows and composer
- **kernel:** Share the synthetic note message builder
- **tui:** Drop unused save_model
- **tools:** Drop the test-only start_bg wrapper
- **server:** Share session, request and task lookups
- **workflows:** Remove native workflows and Cascade
- Remove stems and run single foreground binary
- **store:** Replace SQLite database with plain JSONL log
- Remove incident, otlp, profile, update, and mermaid
- **tui:** Strip dead and redundant slash commands and overlays
- Remove no-op background and reference stubs and slim CLI
- **tui:** Simplify drafts store to minimal per-session snapshot saver
- **tui:** Remove remote reconnect and input-receipt polling, split update module
- **protocol:** Replace string-dispatched JSON Backend with typed methods
- Drop plasma-agent, plasma-version, wording, cache warming, cell migration, provider admin API and dead TUI config
- Remove the resources monitor and stale wording and cache docs
- Drop aclp, prompt suggestions, insights, inspect, session tools, and draft persistence; simplify goal
- **provider:** Remove Gemini, Anthropic, and non-OpenAI presets
- **kernel,tui:** Remove plasma-server, persist 3D orb, style links
- **core:** Unify TOML config editing, remove dead code, and split turn/event reducers
- **plasma-tui:** Extract screen module, group wiring effects, prune dead code
- Remove permission system
- Remove native memory and BFM leftovers
- Prune dead legacy protocol fields, docs, and noisy comments
- **cli,kernel:** Remove plasma trust and project config trust gate

### Documentation

- **tui:** Align the command manifest
- **tui:** Drop the unregistered context command
- **tui:** Describe the shared model selection
- **settings:** Say which output-cap field each wire sends
- **provider:** Use claude-sonnet-5-5 in config examples
- **cells:** Describe planned in-process wasm extensions
- **protocol:** Align input errors with the HTTP contract
- **protocol:** Align message pagination with opaque continuations
- **tui:** Clarify draft file preservation
- Point agents at the isolated TUI driver
- **skills:** Describe Claude Code compatible skills, plugins and permissions
- **skills:** Describe scan limits, argument quoting, hooks and restart behavior
- **skills:** Describe tricky commands, scan order and scoped disallowedTools
- **aclp:** Show registering a loopback memory server as request and notification entries
- **tui:** Document /mode instead of the nonexistent /inline and /fullscreen
- **tui:** List the ProseStrong role in the theme reference
- **tui:** List /return, /quiet and /copy-command in the v1 surface
- **kernel:** Say that a foreground subagent detaches after 2 seconds
- **tools:** Pin that atomic overwrites split hard links
- **stems:** Note the concurrency cap, restarts and edits
- Split oversized paragraphs and fix doctor and colour wording
- Keep platform differences in one page
- Correct the v1 surface counts
- **tui:** Describe the stream draw gap
- **surface:** Remove mermaid, incident, profile, and update
- Rewrite README and docs, add orb logo, strip internal references
- Remove extensions concept and point directly to MCP
- Simplify README commands and add curl release installer
- Redesign README hero with dark/light SVG visuals
- Restore logo-only readme
- Document external MCP-only memory and remove project trust gate notes
- Update README badges, quickstart, and contributing guide
- Align docs, install script, and tui-drive with current behavior
- Align guides and tui-drive harness with current behavior

### Tests

- **kernel:** Wait for both ACLP bindings before reading delivery stats
- **skills:** Avoid unchecked path conversion
- **kernel:** Expect provider attempt lifecycle events
- **cascade:** Allow unwraps in assertions
- **plasma:** Align fixtures with current layout and reconnect behavior
- **cli:** Count structured startup records
- **tui:** Cover manual retry feedback expiry
- **shell:** Reject missing, ambiguous and invalid shell command bodies
- Keep regression fixtures lint clean
- **tools:** Compare numeric macos acl entries
- **kernel:** Verify unconsumed steering reaches the next turn
- **cli:** Verify project policy on a shared server
- **server:** Verify pre-dispatch input rejection
- **server:** Verify prompt admission rejects invalid targets
- **kernel:** Preserve rejected inputs across queue recovery
- **kernel:** Verify detached child queue recovery
- **kernel:** Recover queued input before durable promotion
- **kernel:** Verify detached child cancellation isolation
- **provider:** Verify Responses diagnostics and committed tool replay
- **server:** Verify provider failure causes across replay
- **server:** Verify interruption during provider backoff
- **server:** Verify full queues reject prompts without receipts
- **kernel:** Verify child settlement notifications occur once
- **cli:** Verify queued recovery after a hard kill
- **kernel:** Verify repeated external file reminders
- **mcp:** Verify disconnect joins a pre-header reader
- **mcp:** Verify disconnect joins a pending body reader
- **kernel:** Verify resumed batch cancellation settlement
- **tui:** Isolate stale permission and form snapshots
- **tui:** Characterize interleaved history reconciliation
- **tui:** Restore answered requests after a failed action
- Wait for provider requests instead of racing them
- **kernel:** A skill cut off by a restart fails once, is rejected and never reruns
- **kernel:** Add an ignored swarm load test for descriptor pressure
- **kernel:** Complete a burst of reads with almost no descriptors left
- **kernel:** Release the swarm's children together and report peak descriptors
- **server:** Compile the read slot test without warnings
- **kernel:** Build the swarm load test against the current skill scan
- **kernel:** Cover the ACLP context bound at 65 items, multibyte cuts and model requests
- **aclp:** Prove a prompt hook past its deadline fails open
- **kernel:** Assert steering kept past a cancelled compaction is consumed once
- **kernel:** Assert a denied input's hook context stays out of provider history
- **tui:** Cover a fresh fetch omitting a hook and live versus history decoding
- **tui:** A fresh completion without a retained spawn shows once as its task note
- **tui:** Cover -c, order, child results and no resend when history resumes
- **tui:** Late cancelled, failed and timed-out children stay one ordinary row
- **kernel:** A null, slash, prose or empty model result emits no prompt suggestion
- **tui:** Drop an unused alias from the tool facts test
- **tui:** Elide a lifetime in the search test helper
- **tui:** Pin queue strip and notice rows in short viewports
- **cli:** Read the OTLP collector connection in blocking mode
- **agent:** Update tests for the removed agent modes
- **agent:** Fix fixtures and cheatsheet for the removed agent modes
- **tui:** Find the plasma binary under CARGO_TARGET_DIR in history_resume
- **workflow:** Fix fixtures that relied on the cascade session flag
- **server:** Bound stream-backlog latency relative to idle
- **kernel:** Make restart and absence tests deterministic
- **cli:** Keep the concurrent shells past the foreground grace on fast hosts
- **tools:** Cover a missing home in the Library prune
- **mcp:** Check the resolved exe path so non-Windows builds read it
- **tui:** Build home test states with struct init
- **tui:** Task notes read as label and state
- **kernel:** Wait on workflow state in worktree tests
- **tui:** Bound the wraps a streamed delta costs on a long transcript
- **tui:** Turn off resource warnings in the history resume server
- Prune tests that guard no behavior
- Prune tests and test-only seams that guard no behavior
- **mcp:** Wait for reconnect readiness after relogin reader opens

### Chores

- Add CI workflow and cargo-deny config
- **merge:** Integrate the session-list back path fix
- **merge:** Integrate Cascade with agent slugs
- **merge:** Integrate shared model selection
- **repo:** Apply rustfmt across the workspace
- **kernel:** Remove a stray backup file
- **tui:** Remove unused retry layout import
- **integration:** Merge compact-goal-notice
- **integration:** Merge max-output-docs
- **integration:** Merge retire-sonnet-4-5
- **integration:** Merge sse-cut-frame
- **integration:** Merge inspect-tools-snapshot
- **integration:** Merge tui-recovery
- **integration:** Sync recovered fixes with main
- **integration:** Sync resumed-session changes from main
- **integration:** Merge session navigation from main
- **integration:** Sync agents footer from main
- **integration:** Merge land-fixes branch
- **integration:** Reconcile shell regressions with main
- **integration:** Reconcile provider fixes with main
- **integration:** Merge model refresh from main
- **script:** Add an isolated TUI driver for agents and developers
- **deps:** Drop the stale bincode advisory ignore
- **stems:** Format
- **script:** Add linux-test to run the workspace tests in Docker
- **tui:** Format
- Remove cells directory, code and wording
- **merge:** Integrate origin/main viewport stability and top-anchored welcome
- **deps:** Replace nix with rustix, strip unused features, and clean stale docs
- **protocol,tui:** Drop unused Backend methods, refresh Cargo.lock, update shimmer test
- Update repository URLs to rhighs/plasma
- Enforce guidelines across security, lints, CI, and docs
- Merge origin/main and reconcile MIS-287 fixes
- **release:** V0.3.0

## [0.2.0] - 2026-11-16

### Features

- **fast:** GPT priority tier with a fast setting and /fast
- **tui:** Color recognized slash commands and complete them mid-prompt
- **tui:** Show mode state in slash completion and the settings view
- **tools:** Read tails with a negative offset, edit and read misses say what is close
- **tools:** Shell results end with an exit code line, timeouts hint a retry, bash runs as shell
- **kernel:** Idle prompt-cache warming and a percentage compaction buffer
- **protocol:** Session.list hides archived sessions unless asked
- **cli:** Plasma run, one prompt without the TUI
- **mcp:** Wait two seconds for servers and tell the model which tools joined or left
- **mcp:** OAuth login for remote servers with PKCE, registration and safe token refresh
- **server:** Mcp.server.login and mcp.server.logout with needs_auth in the list
- **cli:** Plasma mcp login and logout, and needs auth in list and test
- **tui:** Log in and out of MCP servers from /mcp
- **kernel:** Stems, scheduled agents defined by markdown files with a cron, a check and creation tools
- **server:** Stem operations, the scheduler loop and the plasma stem commands
- **tui:** The /stem list with run, pause, delete and germination
- **stem:** Runs wait for approval under yolo, with a status line count and an unattended opt-out
- **stem:** Stems in trusted project layers, shadowed by the user's own
- **stem:** Watch and git triggers with debounce and no self-triggering
- **cli:** Plasma service installs a launchd or systemd user unit that keeps the server running
- **kernel:** The prompt asks for a short recap at the end of every turn
- **tui:** /inspect overlay with usage, context, tools and servers tabs
- **stem:** Autonomous runs, a split /stem view and a model picker
- **tui:** Injections from plasma and aclp show as purple strips that open on click; stem runs are read-only
- **tui:** A context bar in the status line marks where compaction starts
- **tui:** Compact command rows hang their output under the call, hide the exit code line and name aclp injections aclp(<server>)
- **aclp:** An on_error policy lets a failed endpoint fail open, closed only for tool and permission guards
- **aclp:** Prompts carry the session's place and servers learn its workspace
- **tui:** The agents panel shows only agents that still run
- **tui:** /settings shows every value with the current one marked, steps with left and right, and keeps the cursor visible
- **tui:** Every /settings row changes its value, opens its picker or says where it is set
- **tui:** /cd expands a leading ~ and $NAME or ${NAME} like a shell
- **tui:** An answer's tool calls fold to one row of what they did, a /settings toggle, and web and MCP calls run in parallel
- **tui:** A long paste shows as one [Pasted text #N +L lines] placeholder that edits as a unit and sends in full
- **kernel:** A failed model call retries up to 8 times with exponential backoff, shown as a retry countdown that /retry ends
- **tui:** Every injection strip opens on a click to its full content and folds on a second
- **provider:** Chat models get the latest step's reasoning back, so they continue a plan instead of re-planning each step
- **tui:** Enter runs a slash command as typed and only tab completes it, slash names are scored before rows are built, and /reload is gone
- **kernel:** Parse and expand SKILL.md templates with uses, arguments, mentions and commands
- **kernel:** Skill capsules imported from harnesses, directories, git and https tarballs, digest-verified and pinned per project, with plasma capsule
- **cli:** Plasma ask prints only the final reply, with --max-chars and --json-schema, and help shrinks to one compact block with one-line usage errors
- **cli:** Plasma login and logout take any key provider, such as gemini or opencode-go, storing the key through the server
- **server:** Skills run by /name through session.command, with command and skill lists, [skills] settings and capsule operations
- **tui:** Skills in /settings with capsule toggles, /update-capsules, argument hints and a skill(name) strip; /skills inserts /name instead of an @ mention
- Improve diagnostics and transcript rendering
- **workflow:** Report squads through native Endurance host effects
- **inspect:** Visualize retained context partitions
- **tui:** Show quiet system stats in the status bar
- **tui:** Start verified history navigation and input receipt UX
- **tui:** Right-align subagent time and show token counts
- **tui:** Expose active sessions for tmux restore
- **tui:** Clarify prompt delivery and harden session handling
- **tui:** Detect tmux truecolor, hyperlinks and clipboard from client features
- **agent:** Add plasma-agent core loop crate and build the kernel step on it

### Fixes

- **cli:** Stop printing the YOLO notice on every launch
- **kernel:** Goals run until achieved instead of pausing at step, length or continuation caps
- **kernel:** Retry a subagent step cut off mid-stream instead of failing its task
- **mcp:** Keep the change diff above the test module
- **tui:** The mcp command entry lists login and logout
- **server:** One explicit arm per stem operation
- **tui:** Drop the fallback model, show default effort and stop setting the terminal title
- **tui:** A queued prompt stays below agent notices until it is delivered
- **kernel:** Turns run without a step cap
- **cli:** Stop renaming the tmux window
- **aclp:** Context items may be content objects and an empty context is no decision
- **tui:** /effort and /theme check the current choice instead of printing ready and running
- **tui:** A compact summary names a server called once without a count
- **tui:** An expanded compact run keeps its summary row, and a click there collapses it
- A gateway's mid-stream rate limit is retried and names its type, and ACLP failures name their cause
- **kernel:** A step cut off mid-stream is requested again whole, and the client clears what the failed attempt streamed
- **provider:** Reasoning goes back only to the model that wrote it, and GPT gets its encrypted reasoning back across tool calls
- Browser openers honor $BROWSER and cargo forces it to true so tests never open a tab
- **provider:** OpenAI-compatible gateways report context sizes under max_input_tokens and similar names, so the context bar and compaction know the window
- **tui:** A turn that fails outside a model step shows its error in the transcript instead of going silently idle
- **provider:** Responses failures without a message name their code and type, and rate limits retry like on the chat wire
- **provider:** Anthropic error frames without a message show their type, through the shared classifier
- **provider:** OpenAI wires drop tool schema patterns with regex lookaround, which OpenAI rejects, and a nested error frame reads as its message
- **tui:** Simplify context usage displays
- **tui:** Scroll the panel under the pointer
- **tui:** Release finished transcript output and simplify subagent labels
- **tui:** Omit unanchored subagent completions from transcript
- **plasma:** Harden session safety and improve live TUI state
- **tui:** Lowercase main session label
- **tui:** Keep active agents below the composer
- **kernel:** Distinguish background launches from shell failures
- **provider:** Preserve optional tools and model output limits
- **tui:** Use escape to interrupt and control-c to clear
- **tui:** Retain live text and final replies in the transcript
- **tui:** Show subagent arrows only on focused rows
- **tui:** Keep progress and picker selections visible in small terminals
- **tui:** Execute highlighted slash completion on enter
- **tui:** Send unmatched slash input as prompts
- **tui:** Send idle prompts straight to the transcript and hide the steer label
- **tui:** Draw titled composer rules at full width
- **tui:** Carry rounded durations and token counts to the next unit
- **provider:** Keep chat tool calls that reuse an index apart
- **server:** Keep plus signs in attachment and path segments

### Refactors

- **tui:** Simplify the /cd variable name check
- Plasma's own files are TOML: [tui] in config.toml, state.toml, server.toml and TOML credentials
- **kernel:** The model's agent tool runs plain subagents and agent types run only when the user mentions @name
- Retire Claude Code and polish transcript rendering

### Documentation

- MCP OAuth, the two second wait, change notes and why there is no pool setting
- **stem:** The stem file format, schedule, check and commands
- **stem:** Regenerate the cheatsheet after the rebase
- Point agents at script/affected for checks
- Cells are the only extension point; ACLP and MCP stay native
- **memory:** Describe the proposed graph design

### Tests

- **server:** The shell step output ends with its exit code line
- **tui:** Drop the machine-dependent frame and memory budget tests
- **kernel:** Drop the timing-dependent notification storm test
- **kernel:** Cut duplicate, variant and trivia tests and share session setup
- **tui-core:** Cut duplicated, trivial and near-identical tests, keeping one per reducer behavior
- Slim server, cli, mcp, tools, provider, protocol, workflow and store suites by about 40%
- **tui:** Cut duplicate, cosmetic and near-identical renderer tests by 42%
- **kernel:** The skill tool loads by name only with [skills] model on, stays bounded with 200 skills, and leaves the prefix byte-identical when off
- **cli:** Capsules import, toggle and update through the real server and plasma capsule
- **kernel:** Avoid expect in wording validation
- **tui:** Wait for idle turns in history resume coverage
- **tui:** Keep tmux session check lint clean

### Chores

- **script:** Add affected to test only the crates a change reaches
- Drop comments pointing at deleted TypeScript files and requirement ids
- Drop doc comments that only restate their item's name
- Remove the specs and design directories
- **build:** Reduce development artifact size
- **tui:** Format compact picker selection window
- **release:** V0.2.0

## [0.1.0] - 2026-11-09

### Features

- **store:** Add the durable event log and session projections on rusqlite
- **kernel:** Add the session kernel with admission, the step loop and restart recovery
- **tools:** Add read, write, edit, glob, grep, shell and question tools with permission rules
- **kernel:** Run tools through plasma-tools with durable permission and question requests
- **provider:** Add Claude and ChatGPT subscription login with token refresh
- **kernel:** Add a minimal system prompt with a checked first-request token budget
- **kernel:** Run lifecycle hooks on ACLP events with native policies and ACLP bindings
- **kernel:** End interrupted steps as aborted and let sessions be renamed
- **server:** Serve the protocol operations and one resumable SSE stream over the kernel
- **cli:** Add the plasma binary that runs the kernel, server and TUI in one process
- **server:** Serve allow-always grants, shell, diff, move, inbox cancel and prompt attachments
- **kernel:** Add subagents with an agent tool, agent definitions and durable tasks
- **cli:** Name the tmux window plasma while it runs
- **workflow:** Run Claude Code-style workflow scripts on QuickJS with a resumable agent journal
- **workflow:** Run workflow scripts as kernel subagents and serve the workflow operations
- **tui:** Show agent tool runs as subagent blocks, flag waiting children, render task notifications
- **cli:** Project .plasma folder with config merge, SYSTEM.md and APPEND.md, plus init and config commands
- **cli:** Nested .plasma layers from ~/.plasma down to the working directory
- **cli:** Trust project allow rules explicitly
- **provider:** Mark rate limits and overloads retryable and keep Retry-After
- **store:** Open a reader on a store directory
- **store:** Open a read-only reader without the store lock
- **cli:** Add sessions, trace and insights
- **kernel:** Add the harness-optimizer built-in agent
- **cli:** Show time to first token in plasma trace
- **tui:** Step through submitted prompts with up and down at the draft edges
- **tui:** Paint the user's prompt in its own warm colour
- **tui:** Click a tool call or subagent to expand it in place instead of ctrl+o
- **provider:** Per-model output caps, context windows and reasoning effort for each wire
- **kernel:** Send output cap and effort, run read-only calls in parallel, continue past the output limit and steer running turns
- **store:** Project session.compacted as a compaction message
- **kernel:** Compact near the window, clear old tool results and point unchanged reads at the earlier read
- **server:** Serve session.compact and list compaction messages
- **tools:** Guide tool choice, ranges, exact edits and delegation in tool descriptions
- **kernel:** Refuse edits of unread files and remind once when a read file changes on disk
- **server:** Log in to ChatGPT from the TUI with /login
- **server:** Log in to any provider cell or a custom OpenAI-compatible one with /login
- **provider:** List models through each provider's documented API
- **tui:** Leave the shell as plasma found it and print only the resume command on exit
- **tools:** Add web_fetch and an optional web_search with markdown, selector and grep reads
- **mcp:** Native MCP client for stdio and streamable HTTP servers, with tools, permissions and doctor output
- **kernel:** Read ACLP bindings from config, count their calls and record richer decisions
- **server:** List, toggle and test ACLP servers, and show their decisions as events and messages
- **tui:** Show ACLP decisions in the transcript and add /aclp
- **store:** Keep session metadata in the session projection
- New sessions get UUID ids and command output is coloured on terminals
- **tools:** Web_search works out of the box with keyless Exa, and provider none turns it off
- **mcp:** List, connect and disconnect MCP servers from /mcp and note failures in the transcript
- **mcp:** Speak MCP 2026-07-28 and fall back to initialize for older servers
- **tui:** Ctrl+a selects the whole draft, then backspace or delete erases it
- **tui:** Fullscreen mouse selection copies only content, never borders, marks or the status row
- **tui:** Expand a write to its content or diff, and ctrl+o expands every tool call
- **server:** Stream session metadata changes as session.updated
- **tui:** Show the session goal, its counter and its state in the status line
- **tools:** Shell takes an optional cwd, and a cwd outside the project root asks
- **tui:** /sessions lists every directory, the location follows the session, and a rejected no-model prompt opens the model picker
- **provider:** Per-model reasoning effort levels from cell files, provider APIs and LiteLLM gateways
- Improve session controls and configuration
- **cli:** Keep a persistent detached server so leaving the TUI never stops sessions
- **tui:** Read and write rows show the lines they span
- **tools:** Background shell with a capped log and a long-sleep detector
- **kernel:** Notify the parent when a background task or workflow ends
- **tui:** Show task notifications as one expandable line
- **mcp:** ${file:PATH} secrets, live server apply, config writers and importers
- **cli:** Plasma mcp and plasma config get|set|path with import and an Endurance preset
- **server:** Mcp and aclp server ops that write the config and apply live
- **tui:** Interactive /mcp and /aclp with add, edit, delete, import and Endurance presets

### Fixes

- **kernel:** Resolve model credentials through the async provider key lookup
- **tools:** Close permission gaps in symlinks, chained shell, search and process groups
- **kernel:** Skip .plasma folders another user owns
- **provider:** Serialize ChatGPT token refresh across sessions
- **kernel:** Send a cut-off tool call's input as an empty object
- **kernel:** Finish failed turns, requeue prompts on restart, retry rate limits, run agents together
- **tools:** Compare exact permission rules literally
- **tui:** Refetch session state when the stream sends stream.reset
- **server:** Unique SSE ids, resets for lost events, early body limit and request validation
- **tui:** Scope location reads to the launch directory from the handshake
- **cli:** Send the launch directory, serve attached clients, verify discovery and clean up on signals
- **install:** Replace binaries by rename instead of overwriting them in place
- **kernel:** Record usage on failed steps and time to first token on finished ones
- **protocol:** Decode event payloads without cloning them
- **tui:** Keep client notices in time order across a message refetch
- **tui:** Reread the tasks of a finished child that runs agents of its own
- **tui:** Keep transcripts only for the active session's scope
- **tui:** Hide or refuse commands the server cannot answer, and undo only what it can
- **smoke:** Write the model to ~/.plasma/config.toml, which plasma reads
- **workflow:** Bound scripts, logs and values, and keep resume and budget exact
- **workflow:** Start a retried run once, cache stream folds, discover off the runtime
- **smoke:** Match text across cells a diff repaint skipped
- **cli:** Report no sessions instead of failing before the first run
- **tui:** Keep the blank line between a frozen markdown prefix and its live tail
- **tui:** Log dropped oversized and malformed event frames when the stream disconnects
- **cli:** Resolve the plasma symlink before locating plasma-tui
- **tui:** Complete a slash command without a trailing space
- **kernel:** Satisfy clippy in the MCP tool filter and tests
- **kernel:** Keep an ACLP server's counters across a reload
- **kernel:** Run /goal in the kernel and implement session.synthetic so a goal keeps working until it is complete
- **kernel:** A disabled MCP server has no negotiated revision
- **tui:** Take the last selectable row with next_back
- **tui:** The status row says Working while a tool runs instead of repeating the command
- **provider:** Chat gateways get reasoning effort for claude and gpt models by name, and Responses summary parts stay apart
- **tui:** Every explicit model choice is remembered for the next session
- **tools:** A blank selector or grep on web_fetch means not set instead of an error
- **provider:** Glm models get low, medium and high effort levels
- **provider:** Chat wire shows inline think tags, reasoning_text and reasoning_details as reasoning
- **tui:** Write rows show a line span instead of repeating the diff count

### Performance

- **tools:** Group grep hits under their file and drop the restated output format
- **provider:** Mark Anthropic cache breakpoints and report input usage from message_start
- **kernel:** Trim the system prompt, agent listing and task notification and keep the prefix stable

### Refactors

- **provider:** Drop the Claude subscription login
- **store:** Drop the unused prune
- **tui:** Drop the unused reconnect policy and events the server never emits

### Documentation

- Describe the all-Rust plasma and drop the TypeScript docs
- Describe session insights
- Rewrite the README around minimalism, speed and the self-improving harness
- Record per-component request tokens before and after the token diet
- **tui:** Point the cheatsheet and smoke comment at the Rust manifest check and smoke script
- Describe effort settings and the step loop
- Describe compaction, tool-result clearing and unchanged reads
- Describe read-before-edit and file change reminders
- **tui:** Regenerate the cheatsheet for the new /exit description
- ACLP servers in settings, CLI, extensions and architecture
- **tui:** Keep the /goal loop note out of the keybind id check
- Document per-model reasoning effort levels
- Document task notifications and background shell
- **settings:** A second responses cell gives a gateway its gpt reasoning summaries
- Drop the CI sentence from the agent guide

### Tests

- **smoke:** Wait for the registration and match the rendered notification quotes
- **cli:** Kill spawned plasma processes when a serve test fails
- **kernel:** Measure request tokens per component for a four-step and a subagent turn
- **server:** Read the file before overwriting it in the project grant test
- **tui:** Qualify the shell_word calls in the wiring tests
- **mcp:** Build the test client with the provider's TLS setup so the workspace lane passes
- **tui:** Cover ACLP lines, the failure burst and /aclp in every tier
- **cli:** Cover plasma aclp add, trust, test, toggle and remove
- **server:** Count the ACLP handlers in the operation coverage check
- **smoke:** Match screen text in linear time, add a watchdog, and cover the goal loop
- Restore the goal tests after the rebase
- **smoke:** A drag over a wrapped draft copies only the draft and a drag from chrome copies nothing
- **tui:** Selection tests return results instead of using expect
- **tui:** Write expansion tests return results instead of using expect
- **tui:** Goal footer tests return results instead of using expect
- **kernel:** The no-model error names /models and the config key
- **tui:** Picking a model also persists it
- **provider:** Gateway effort test follows per-model levels
- **tui:** Cycle delivery in the aclp add form test

### Chores

- **merge:** Integrate rust-store
- **merge:** Integrate provider-cells
- **merge:** Integrate the pre-cutover repo cleanup
- **merge:** Integrate the rust tools crate
- **merge:** Integrate main into kernel-u3
- **merge:** Integrate the rust session kernel
- **merge:** Integrate chatgpt subscription login
- **merge:** Integrate the minimal system prompt budget
- **merge:** Integrate the ACLP hook chain
- **merge:** Integrate the rust server and plasma cli
- **merge:** Integrate subagents and durable tasks
- **merge:** Integrate main into server-gaps
- **merge:** Integrate main into server-gaps
- **merge:** Bring subagents and durable tasks into workflow-engine
- **merge:** Integrate the workflow engine
- **merge:** Integrate main into server-gaps
- **merge:** Integrate the rust server gaps
- Delete the TypeScript tree
- Rust-only install and CI
- **merge:** Integrate the typescript cutover
- **merge:** Integrate the security fixes
- **merge:** Integrate the kernel fixes
- **merge:** Integrate session insights
- **merge:** Integrate the server, CLI and SSE fixes
- **merge:** Integrate main into fix-workflow
- **merge:** Integrate the workflow engine fixes
- **merge:** Integrate the workflow engine fixes from main
- **merge:** Integrate the TUI fixes
- **merge:** Integrate click-to-expand and TUI cleanups
- **merge:** Integrate context compaction and tool-result clearing
- Format the ACLP changes
- **tui:** Format the selection change
- Remove the local gate script; verify touched crates and leave the full workspace to CI
- Remove the PTY smoke script and its CI job
- **tui:** Drop a redundant borrow in the status row

