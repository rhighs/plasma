# Changelog

All notable changes to Plasma. Generated from conventional commits with `git cliff -o CHANGELOG.md`.

## [Unreleased]

- Remove Fast mode and its GPT priority tier. Existing `fast` config keys are ignored, and saved session metadata is left intact.
- **provider:** List only supported reasoning efforts for GPT-5.2 Pro and its dated snapshot, keeping the built-in Chat fallback cap.
- **tui:** Distinguish unreported child usage from zero and keep newer usage and task status when delayed snapshots arrive.
- **tui:** Retry rejected prompts with the current delivery mode, preserving edited drafts and clearing an untouched restored draft even after cursor or selection changes.
- **tui:** Preserve independently retyped drafts when an earlier submission with identical text is admitted late.
- **kernel:** Cancel background shell commands when deleting their local session, even if they detach during deletion.
- **tui:** Restore attached ancestry and descendant request queues on reconnect without reviving detached branches or duplicating pending queue reads. Retry stale permission and form reads only for sessions still in scope.
- **skills:** Discover `SKILL.md` folders under `~/.plasma/skills` and `.plasma/skills` as slash commands. The frontmatter name defaults to the folder name. Global skills need no approval; project skills require local `plasma skill approve <folder>` and reapproval after bundle changes. Project skills can't override built-in or global commands.
- **tui:** Show `Loading skill /name…` below the invocation, then update the line when loading succeeds, fails or is canceled. Keep the skill body collapsed by default.
- **tui:** Keep the Tasks picker open with nothing selected when its selected session disappears. Enter no longer opens an unrelated child when the focused agent is gone or has no session.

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
- **cli:** Plasma ask prints only the final reply, with --max-chars and --json-schema, and help shrinks to one compact block with one-line usage errors
- **cli:** Plasma login and logout take any key provider, such as gemini or opencode-go, storing the key through the server
- **server:** Skills run by /name through session.command, with command and skill lists, [skills] settings
- **tui:** Skills in /settings with argument hints; /skills inserts /name into the draft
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

