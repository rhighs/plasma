# Upstream issue tracking

Upstream issues mined from anomalyco/opencode for this fork (base `c0d49f1`). Each was checked against the v2 code at the base commit; "code-verified" means an independent reviewer re-traced the mechanism. Status: **done** (fixed here, with a regression test), **partial**, **n/a** (does not apply to v2 or to removed surfaces), **backlog** (not taken yet).

## MCP process lifecycle

| Issue | Severity | Applies to v2 | Reproduced / verified | Existing PR/fix | Approach | Status |
|---|---|---|---|---|---|---|
| [#51003](https://github.com/anomalyco/opencode/issues/51003) Global stdio MCPs spawn once per loaded directory (one fleet per Location) | high | yes | code-verified (confirmed) | PR #46210 (closed (compliance bot)); PR #46074 (open, base v2); PR #48730 (open, base v2) | not taken | backlog |
| [#50758](https://github.com/anomalyco/opencode/issues/50758) stdio MCP child processes not terminated on service restart / config reload (location graph leaked by RcMap) | high | yes | code-verified (confirmed) | PR #46074 (open, base v2) | not taken | backlog |
| [#50363](https://github.com/anomalyco/opencode/issues/50363) Orphaned local MCP server processes accumulate after sessions end | high | partially | code-verified (confirmed) | PR #50509 (open, base dev); PR #46312 (and closed #46254, #37731) (open/closed, base dev); PR #46074 (open, base v2) | not taken | backlog |
| [#50780](https://github.com/anomalyco/opencode/issues/50780) Server stop/restart orphans MCP stdio (docker) children | medium | partially | code-verified (confirmed) | none | not taken | backlog |
| [#48743](https://github.com/anomalyco/opencode/issues/48743) Many MCP servers cold-start concurrently and are marked failed, never retried | medium | partially | code-verified (confirmed) | PR #25670 / #27562 (closed) | not taken | backlog |
| [#50807](https://github.com/anomalyco/opencode/issues/50807) Numeric MCP `timeout` makes the whole server entry disappear from normalized config | medium | yes | code-verified (confirmed) | PR #50911 (open, base dev); PR #50810 (closed (compliance bot)) | not taken | backlog |
| [#38266](https://github.com/anomalyco/opencode/issues/38266) stdio MCP connection drops mid-session and tools become permanently unavailable (no auto-restart) | low | partially | code-read | none | not taken | backlog |
| [#42270](https://github.com/anomalyco/opencode/issues/42270) service restart/stop leaves stale daemon (and its MCP children) running | low | unclear | code-read | PR #48591 (closed, base dev) | not taken | backlog |

## Provider streaming, network timeouts, retry UX, and model/provider catalog normalization

| Issue | Severity | Applies to v2 | Reproduced / verified | Existing PR/fix | Approach | Status |
|---|---|---|---|---|---|---|
| [#37580](https://github.com/anomalyco/opencode/issues/37580) SSE stream silently dropped mid-response hangs session/subagents forever (chunkTimeout has no default) | high | partially | reproduced: test hangs without fix | PR #49229 (OPEN); PR #50914 (MERGED (in base)); PR #48158 / #46802 (CLOSED) | Runner fails a model stream after OPENCODE_STREAM_IDLE_TIMEOUT_MS (default 10 min) of silence with a retryable transport error | done |
| [#46692](https://github.com/anomalyco/opencode/issues/46692) chunkTimeout and timeout are silently ignored on the v2 native provider path | high | yes | reproduced: runner tests hang/fail without fix | PR #49229 (OPEN); PR #48158 (re-file of #46802) (CLOSED) | Resolved models carry the provider chunkTimeout and timeout; the runner uses chunkTimeout as the stream idle bound and timeout as a whole-attempt bound on every transport | done |
| [#47605](https://github.com/anomalyco/opencode/issues/47605) Missing Content-Type bypasses model response body timeout and leaves sessions busy indefinitely | medium | partially | code-verified (overstated) | PR #47621 (OPEN) | not taken | backlog |
| [#15988](https://github.com/anomalyco/opencode/issues/15988) Add "Retry Now" to skip rate-limit retry countdown | medium | partially | code-verified (confirmed) | community plugins (gist Trung0246 manual-retry-tui, aleks-spv/opencode_retrypush) (external) | not taken | backlog |
| [#6231](https://github.com/anomalyco/opencode/issues/6231) Auto-discover models from OpenAI-compatible provider endpoints | medium | yes | reproduced: plugin tests and TUI smoke | yuhp/opencode-models-discovery (community plugin) (external); PLOKMCHINA/opencode-models-sync script (external) | Config providers with an OpenAI-compatible package list {baseURL}/models (default on for loopback, `settings.discover` opt-in/out); declared models win, failures keep the last list | done |
| [#42856](https://github.com/anomalyco/opencode/issues/42856) opencode2: user-defined local provider models never enter the model catalog | medium | partially | reproduced: normalization test drops the provider | PR #51365 (OPEN) | PR #51365 (partial config capabilities) plus per-model validation: an invalid model is skipped with its own diagnostic, the provider stays | done |
| [#36117](https://github.com/anomalyco/opencode/issues/36117) fix(server): await catalog readiness for model and provider reads | medium | yes | reproduced: server route test returns a partial catalog | PR #36131 (CLOSED); PR #50619 (OPEN) | Model, provider, agent and command reads wait for plugin activation (503 after 10 s); the client reloads them on plugin.updated | done |
| [#50236](https://github.com/anomalyco/opencode/issues/50236) acp: session/new catalog ignores config providers, agents, and default model since 2.0.4 | medium | partially | code-verified (overstated) | PR #50619 (OPEN) | not taken | backlog |
| [#43519](https://github.com/anomalyco/opencode/issues/43519) chunkTimeout resets on SSE comment heartbeats; keepalive-warm stalled streams never time out | low | partially | code-read | none | The runner enforces chunkTimeout on parsed stream events, which keepalive comments never produce; no transport-level test with comment frames | partial |
| [#43805](https://github.com/anomalyco/opencode/issues/43805) deepseek-v4-flash-free missing from Zen provider dropdown despite existing in /zen/v1/models | low | no | code-read | none | not taken | backlog |
| [#17648](https://github.com/anomalyco/opencode/issues/17648) Session processor retries indefinitely with unbounded exponential backoff | low | no | code-read | PR #17668 / #30040 (v1-only) | not taken | backlog |
| [#47328](https://github.com/anomalyco/opencode/issues/47328) [desktop] Startup blocked up to 5 min by models.dev fetch under global Flock | low | no | code-read | none | not taken | backlog |
| [no upstream issue] x-opencode-project/session/client headers sent to every model provider | low | yes | code-verified | none | Sent only to the OpenCode Zen and Go gateways | done |

## Compaction and context budgeting

| Issue | Severity | Applies to v2 | Reproduced / verified | Existing PR/fix | Approach | Status |
|---|---|---|---|---|---|---|
| [#43250](https://github.com/anomalyco/opencode/issues/43250) keep.tokens is not honoured: compaction split walk-back is unbounded and skips synthetic messages | high | yes | code-verified (confirmed) | skyzhao1223/opencode#6 (closed (fork PR, base v2)); skyzhao1223/opencode#3 (open (fork PR)); anomalyco/opencode#46364 (open (base dev, v1 packages/opencode)) | not taken | backlog |
| [#50814](https://github.com/anomalyco/opencode/issues/50814) compaction: model emits tool calls as literal text after compaction (stringified recent history) | high | yes | code-verified (confirmed) | none | not taken | backlog |
| [#44094](https://github.com/anomalyco/opencode/issues/44094) core: compaction ignores agents.compaction.model since shared model request refactor (v2) | medium | yes | code-verified (confirmed) | anomalyco/opencode#41594 (closed (v1, packages/opencode)); anomalyco/opencode#15525 (and 14644/14665/15522-15524) (closed) | not taken | backlog |
| [#48827](https://github.com/anomalyco/opencode/issues/48827) Auto-compaction loops when irreducible context exceeds the usable window (plus #48847 fail-fast, #51346 oversized attachment) | medium | partially | code-verified (confirmed) | anomalyco/opencode#48828 (closed (v1)); anomalyco/opencode#50233 (open (base dev, v1)); anomalyco/opencode#48852 (closed (v1)) | not taken | backlog |
| [#50474](https://github.com/anomalyco/opencode/issues/50474) compaction: auto-compaction loops when provider reports input tokens above the model's context limit | medium | yes | code-verified (confirmed) | anomalyco/opencode#50796 (open (base v2)); anomalyco/opencode#50537 (open (base dev, v1)) | not taken | backlog |
| [#39620](https://github.com/anomalyco/opencode/issues/39620) AWS Bedrock 429 'Too many tokens, please wait before trying again' triggers auto-compaction instead of retry | medium | yes | code-verified (confirmed) | anomalyco/opencode#39623 (closed unmerged (v1 packages/llm + packages/opencode)); anomalyco/opencode#39621 (closed unmerged (v1)) | not taken | backlog |
| [no upstream issue] Tool output size in context: truncation bypass via metadata.truncated, grep/glob unbounded limit, no pruning in v2 (Phase 32) | medium | yes | code-verified (confirmed) | none | not taken | backlog |
| [#44080](https://github.com/anomalyco/opencode/issues/44080) compact silently lands reasoning-only (empty-body) summaries, causing irrecoverable context loss | low | partially | code-read | anomalyco/opencode#42063 (closed unmerged (v1)) | not taken | backlog |
| [#48844](https://github.com/anomalyco/opencode/issues/48844) 'Session too large to compact': the summarization request itself has no size budget (also #46164) | low | partially | code-read | anomalyco/opencode#51238 + #51447 (merged (v2, in base)); anomalyco/opencode#48845, #51121 (closed / open (v1 dev)) | not taken | backlog |
| [#43247](https://github.com/anomalyco/opencode/issues/43247) Compaction sends no dedicated system prompt / nothing tells the model it has no tools | low | partially | code-read | skyzhao1223/opencode#7 (closed (fork)) | not taken | backlog |
| [#50338](https://github.com/anomalyco/opencode/issues/50338) AI SDK V2 providers silently lose usage (and finish reason), affecting compaction budgeting | low | partially | code-read | anomalyco/opencode#50797 (open (base v2)); anomalyco/opencode#50414, #50540 (open (v1)) | not taken | backlog |
| [#48543](https://github.com/anomalyco/opencode/issues/48543) Compaction persists a summary boundary when the request never returned | low | no | code-read | none | not taken | backlog |

## permissions/questions/forms persistence and TUI question UI

| Issue | Severity | Applies to v2 | Reproduced / verified | Existing PR/fix | Approach | Status |
|---|---|---|---|---|---|---|
| [#51343](https://github.com/anomalyco/opencode/issues/51343) core: 60m idle location eviction interrupts a running session and rejects pending questions | high | yes | reproduced in location-activity test | #51583 (open (v2)); #48730 (open (v2)) | Locations owning running sessions are never evicted by the inactivity sweep | done |
| [#36347](https://github.com/anomalyco/opencode/issues/36347) V2: preserve permission and question waits across server restart | medium | yes | code-verified (confirmed) | #44516 (merged (v2, in base)); #36591 (closed (v2)); #44342 (closed (dev)) | not taken | backlog |
| [#43376](https://github.com/anomalyco/opencode/issues/43376) TUI hangs after a multi-question prompt (question tool, 3 questions) — keys and Ctrl+C unresponsive | medium | partially | code-verified (overstated) | none | not taken | backlog |
| [#44747](https://github.com/anomalyco/opencode/issues/44747) Subagent permission request is silently dropped: parent session stuck busy, interrupt is a no-op | medium | partially | code-verified (confirmed) | #35073 (v1) (closed) | not taken | backlog |
| [#50157](https://github.com/anomalyco/opencode/issues/50157) permission: rejection feedback is replaced by generic tool errors | medium | yes | code-verified (confirmed) | #50158 (open (v2)) | not taken | backlog |
| [#48456](https://github.com/anomalyco/opencode/issues/48456) permissions: V2 "Always allow" silently overrides configured "ask" across future project sessions | medium | yes | code-verified (confirmed) | none | not taken | backlog |
| [#36585](https://github.com/anomalyco/opencode/issues/36585) tui: pending forms become unanswerable after managed service restart | low | partially | code-read | #44516 (merged (v2, in base)); #36591 (closed (v2)); #44507 (closed (v2)) | not taken | backlog |
| [#44857](https://github.com/anomalyco/opencode/issues/44857) tui: clipboard-pasted text lands with multi-second delay in question dialog answer field | low | partially | code-read | #44849 (merged (v2, in base)) | not taken | backlog |
| [#44471](https://github.com/anomalyco/opencode/issues/44471) tui: pending question form lost after client reconnect — unexitable modal (FormNotFoundError loop) | low | partially | code-read | #44516 (merged (v2, in base)); #51583 (open (v2)) | not taken | backlog |
| [#51567](https://github.com/anomalyco/opencode/issues/51567) Permission prompt stays visible after request is no longer found | low | partially | code-read | #50595 (open (dev)) | not taken | backlog |
| [#34853](https://github.com/anomalyco/opencode/issues/34853) fix(core): serialize V2 prompt settlement around event publication | low | yes | code-read | #44340 (closed (dev)) | not taken | backlog |
| [#43413](https://github.com/anomalyco/opencode/issues/43413) subagent view: permission prompts should appear inline instead of forcing exit to main screen | low | yes | code-read | none | not taken | backlog |
| [#44807](https://github.com/anomalyco/opencode/issues/44807) server: crashed run leaves zombie "running" session that blocks all message delivery, plus unrepliable ghost forms | low | partially | code-read | #44516 (merged (v2, in base)) | not taken | backlog |
| [#36604](https://github.com/anomalyco/opencode/issues/36604) TUI: pending permission/question prompts lost after detach + reattach, wedging the session | low | no | code-read | #36603 (closed (dev)); #44342 (closed (dev)) | not taken | backlog |

## Esc/interrupt/cancel semantics and stuck states

| Issue | Severity | Applies to v2 | Reproduced / verified | Existing PR/fix | Approach | Status |
|---|---|---|---|---|---|---|
| [#42960](https://github.com/anomalyco/opencode/issues/42960) V2: esc interrupt broken | high | yes | code-verified | PR #48607 (open) | Single Esc interrupts regardless of prompt focus; errors surface as toast; hint shows 'interrupting' | done |
| [#36644](https://github.com/anomalyco/opencode/issues/36644) V2: Agent does not stop working after reject or esc | high | yes | reproduced in session-execution test | none | Declines now settle as user stops (claim released, no resume on boot); Esc no longer auto-resumes | partial |
| [#51169](https://github.com/anomalyco/opencode/issues/51169) Interrupting a turn never aborts the language model: doStream gets no abortSignal | medium | yes | reproduced: test hangs without fix | PR #51170 (open); PR #51463 (open) | Stream scope owns an AbortController passed as abortSignal to doStream | done |
| [#40645](https://github.com/anomalyco/opencode/issues/40645) ESC interrupt not taking effect immediately; queued messages keep firing alternately | medium | partially | code-verified | none | Esc interrupts with resume:false so queued steers do not restart the turn | done |
| [#42120](https://github.com/anomalyco/opencode/issues/42120) core: bound server-side interrupt settlement latency | medium | partially | code-read | PR #42539 (closed (unmerged)); PR #42115 (closed (unmerged)) | not taken | backlog |
| [#45859](https://github.com/anomalyco/opencode/issues/45859) session: steer interrupt leaves partial assistant message in transcript, causing model self-degradation | medium | partially | code-read | none | not taken | backlog |
| [#11112](https://github.com/anomalyco/opencode/issues/11112) always stuck at "Preparing write..." | medium | partially | code-read | none | not taken | backlog |
| [#11865](https://github.com/anomalyco/opencode/issues/11865) Tasks/Subagents with Codex / OpenAI are frequently getting stuck with no timeout/retry, which then hangs the session forever | medium | partially | code-read | PR #13846 / #36755 / #20103 / #13321 (closed/open) | not taken | backlog |
| [#36423](https://github.com/anomalyco/opencode/issues/36423) v2: subagent: no cancellation support for background subagents | medium | yes | code-read | PR #48352 (shell_stop, referenced in #36424) (unknown/open) | not taken | backlog |
| [#44791](https://github.com/anomalyco/opencode/issues/44791) [Bug] Esc abort of task tool still loses task_id on v1.18.21 | low | no | code-read | none | not taken | backlog |
| [#37007](https://github.com/anomalyco/opencode/issues/37007) Cannot interrupt/stop long-running commands executed via the bash tool | low | no | code-read | PR #44601 (closed) | not taken | backlog |
| [#48838](https://github.com/anomalyco/opencode/issues/48838) v2: interrupting the shell tool while command creation is pending can orphan the process manager | low | yes | code-read | none | not taken | backlog |
| [#40955](https://github.com/anomalyco/opencode/issues/40955) Queued messages are silently dropped when a turn is interrupted | low | no | code-read | PR #40956 (closed); PR #44810 (closed) | not taken | backlog |
| [#39736](https://github.com/anomalyco/opencode/issues/39736) tui: undo fails for admitted message after interrupt | low | partially | code-read | PR #49636 (open); PRs #39743, #40130, #41344 (closed) | not taken | backlog |

## subagents/tasks state model

| Issue | Severity | Applies to v2 | Reproduced / verified | Existing PR/fix | Approach | Status |
|---|---|---|---|---|---|---|
| [#50751](https://github.com/anomalyco/opencode/issues/50751) subagent: background subagent's resumed turn completes but the parent session never receives the completion notification | high | yes | code-read | PR #49305 fix(core): await child background work before subagent completion (v2) (OPEN); PR #46944 refactor(core): share subagent job execution with recovery (v2) (OPEN) | not taken | backlog |
| [#48826](https://github.com/anomalyco/opencode/issues/48826) [BUG] V2: subagent with pending background work (task/shell, background: true) marked completed early — results never collected | high | yes | code-read | PR #49305 (v2) (OPEN) | not taken | backlog |
| [#50598](https://github.com/anomalyco/opencode/issues/50598) agents: markdown frontmatter "permissions" (V2) parsed but never applied to sessions | high | yes | code-read | PR #51669 fix(agent): v2 permissions silently discarded when frontmatter has a stray v1 key (CLOSED (auto-closed, template)) | not taken | backlog |
| [#46461](https://github.com/anomalyco/opencode/issues/46461) Feature: per-subagent timeout / tool-call budget — one stalled child hangs the parent indefinitely | medium | yes | code-read | PR #32425 / #44748 (interrupt/cancel subagent) (OPEN) | not taken | backlog |
| [#50849](https://github.com/anomalyco/opencode/issues/50849) core: legacy Markdown agent silently drops "model: provider/model#variant" — subagent inherits parent model | medium | yes | code-read | none | not taken | backlog |
| [#49027](https://github.com/anomalyco/opencode/issues/49027) Agent config extra fields are forwarded verbatim into upstream provider requests, causing invalid_request_error | low | partially | code-read | none | not taken | backlog |
| [#43179](https://github.com/anomalyco/opencode/issues/43179) [BUG]: Primary-agent switches silently keep the previous agent's model in V2 | low | partially | code-read | PR #47260 fix(tui): restore agent and model selection parity (MERGED); PR #47286 fix(app): align desktop agent and model switching (MERGED); PR #25363 (OPEN) | not taken | backlog |
| [#51612](https://github.com/anomalyco/opencode/issues/51612) Bug: `opencode/xxxxx-model` fails when used by a custom subagent | low | yes | code-read | none | not taken | backlog |
| [#51071](https://github.com/anomalyco/opencode/issues/51071) v2: subagent model overrides are accepted without user authorization | low | yes | code-read | none | not taken | backlog |
| [#6651](https://github.com/anomalyco/opencode/issues/6651) [FEATURE]: Dynamic model selection for subagents via Task tool | low | no | code-read | PR #11377 model tier selection (OPEN); PR #34947 dispatch controls to the task tool (OPEN); PR #35800 runtime model override for task tool (OPEN) | not taken | backlog |

## Session history performance, memory growth, DB growth

| Issue | Severity | Applies to v2 | Reproduced / verified | Existing PR/fix | Approach | Status |
|---|---|---|---|---|---|---|
| [#51620](https://github.com/anomalyco/opencode/issues/51620) tui: RSS grows unbounded around ~300k-token sessions, OOM-killed at ~30 GB (v2.0.18, Linux) | high | unclear | code-read | #38177 (closed); #37486/#37487 (closed) | not taken | backlog |
| [#30086](https://github.com/anomalyco/opencode/issues/30086) High CPU usage in newer versions of OpenCode | medium | partially | code-read | #42952 (merged); anomalyco/opentui#1339 (open (upstream)); #36449/#46211/#50034 (closed) | not taken | backlog |
| [#37792](https://github.com/anomalyco/opencode/issues/37792) tui: ignore foreign-session events until the session is followed | medium | yes | code-read | #38177 (closed); #37486/#37487 (closed) | not taken | backlog |
| [#36441](https://github.com/anomalyco/opencode/issues/36441) 2.0: Scope event streams and bound event payloads (incl. #36444 bound event projections) | medium | yes | code-read | #36442 (merged); #37559 (closed); #37486/#37487/#37585/#37586 (closed) | not taken | backlog |
| [#42263](https://github.com/anomalyco/opencode/issues/42263) Memory leak: PDF attachments are base64-encoded without size limit and re-encoded every turn, causing OOM | medium | partially | code-read | #46182 (open (base dev, stacked on #46175)); #4334 (closed) | not taken | backlog |
| [#43891](https://github.com/anomalyco/opencode/issues/43891) tui: background subagent load freezes tab switching and text input | medium | partially | code-read | #38177 (closed) | not taken | backlog |
| [#51497](https://github.com/anomalyco/opencode/issues/51497) perf(v2): every LLM call re-reads and re-decodes the full session history (O(n) per step, O(n^2) per session) | low | yes | reproduced with script/bench-session-history.ts | #51499 (closed (draft, marked NOT READY)); #51525 (closed (bot-closed for PR template)) | Cache decoded history per db+session; light scan (id, seq, time_updated, octet_length) and decode only changed rows; projector invalidates rewrites. bench: 5k msgs 32ms -> 5.9ms/step | done |
| [#33356](https://github.com/anomalyco/opencode/issues/33356) Unbounded growth of the `event` table: opencode.db reaches 13GB+, mostly `message.updated.1` snapshots (no retention/compaction) | low | partially | code-read | #47510 (open (base dev)); #41711 (open (base dev)); #42771 (open (base dev)) | v2 does not persist the event table locally (Bus persist is off; only the removed workerd host enabled it) | n/a |
| [#51340](https://github.com/anomalyco/opencode/issues/51340) serve: RSS grows with activity and remains elevated while idle | low | partially | code-read | none | not taken | backlog |
| [#46094](https://github.com/anomalyco/opencode/issues/46094) server: every reasoning delta appends an empty reasoning part (quadratic message growth, subagent TPS collapse) | low | no | code-read | #45864 (merged (per bot comment)) | not taken | backlog |

## TUI reliability and rendering

| Issue | Severity | Applies to v2 | Reproduced / verified | Existing PR/fix | Approach | Status |
|---|---|---|---|---|---|---|
| [#42264](https://github.com/anomalyco/opencode/issues/42264) TUI: text disappears during LLM streaming, main thread stuck in timerfd busy-loop (TreeSitter worker stack overflow) | high | partially | code-read | opentui #1331 (upstream, in 0.5.12) (merged upstream); PR #40698 (closed (v2)); PR #46413 (closed (v2)) | not taken | backlog |
| [#41696](https://github.com/anomalyco/opencode/issues/41696) opencode2 became stuck starting its managed background server | high | yes | code-read | PR #41793 (merged (v2, in base)); PR #50784 (open (v2)); PR #49069 (open (v2)) | not taken | backlog |
| [#41284](https://github.com/anomalyco/opencode/issues/41284) TUI freezes on blank screen at startup, no error, requires force-kill | medium | partially | code-read | PR #42885 (closed (dev/v1)); PR #48575 (closed (stacked on palette-fast-boot)); PR #48570 (merged (v2, in base)) | not taken | backlog |
| [#42306](https://github.com/anomalyco/opencode/issues/42306) TUI: main thread burns ~100% CPU continuously redrawing a spinner (~15fps writev to tty) with no active output | medium | yes | code-read | none | not taken | backlog |
| [#28656](https://github.com/anomalyco/opencode/issues/28656) Code parts are blank in TUI on Centos 7 (tree-sitter grammars downloaded at runtime; air-gapped) | medium | yes | code-read | PR #43496 (closed (dev/v1)) | not taken | backlog |
| [#31916](https://github.com/anomalyco/opencode/issues/31916) TUI hangs on 'Preparing to write...' with large file content (unbounded diff rendering) | medium | partially | code-read | PR #35546 (closed (dev)) | not taken | backlog |
| [#39342](https://github.com/anomalyco/opencode/issues/39342) TUI: CodeRenderable posts redundant full-document Tree-sitter highlights during Markdown streaming | low | partially | code-read | opentui 0.5.x coalescing (merged upstream) | not taken | backlog |
| [#36043](https://github.com/anomalyco/opencode/issues/36043) TUI scroll freezes for seconds during fast-streaming responses (message.part.delta applied per-chunk with no batching) | low | no | code-read | PR #36090 (closed (v2)); PR #48431 (open (dev/v1)) | not taken | backlog |

## undo/revert safety and checkpoints

| Issue | Severity | Applies to v2 | Reproduced / verified | Existing PR/fix | Approach | Status |
|---|---|---|---|---|---|---|
| [#51360](https://github.com/anomalyco/opencode/issues/51360) [BUG]: Message revert/undo frequently corrupts session state — conversations and file changes get scrambled | high | yes | code-read | PR #47264 fix(core): preserve original files after failed undo (open); PR #46974 fix: preserve revert consistency (open); PR #47029 fix(core): batch git operations during undo (open) | not taken | backlog |
| [#37751](https://github.com/anomalyco/opencode/issues/37751) V2 session revert can race with session execution | high | yes | code-read | PR #37752 fix(core): serialize v2 session reverts (closed (stale-bot)); PR #46974 fix: preserve revert consistency (open) | not taken | backlog |
| [#33940](https://github.com/anomalyco/opencode/issues/33940) Undo in one session reverts all sessions | high | partially | code-read | PR #47861 fix(snapshot): scope revert patches and guard deletions (open); PR #45141 fix(snapshot): severe data loss on restore from a subdirectory (closed) | not taken | backlog |
| [#46783](https://github.com/anomalyco/opencode/issues/46783) Running UNDO command deletes a file that was just read | high | partially | code-read | PR #47861 fix(snapshot): scope revert patches and guard deletions (open) | not taken | backlog |
| [#44357](https://github.com/anomalyco/opencode/issues/44357) doing /undo and then quickly sending next matches glitches and hides our new chat instruction under a 'reverted' label | medium | partially | code-read | PR #46974 fix: preserve revert consistency (open); PR #47343 fix(tui): undo pending prompts and active sessions (merged) | not taken | backlog |
| [#43034](https://github.com/anomalyco/opencode/issues/43034) TUI /redo can move the revert boundary backwards and delete session history | medium | partially | code-read | PR #43035 fix(tui): pick redo target by message order, not ID (closed) | not taken | backlog |
| [#42370](https://github.com/anomalyco/opencode/issues/42370) Changes don't discard when message is reverted | medium | yes | code-read | PR #46395 feat(snapshot): restore file changes on undo in non-Git projects (closed) | not taken | backlog |
| [#44511](https://github.com/anomalyco/opencode/issues/44511) v2: redesign filesystem snapshots around mutation epochs | medium | yes | code-read | PR #45141 fix(snapshot): restore from a subdirectory (closed) | not taken | backlog |
| [#40586](https://github.com/anomalyco/opencode/issues/40586) [BUG] High cpu usage and opencode not responding on undo/redo feature | medium | unclear | code-read | PR #47029 fix(core): batch git operations during undo (open) | not taken | backlog |
| [#42597](https://github.com/anomalyco/opencode/issues/42597) Snapshot mechanism stalls on large workspaces: ~1min per git snapshot, permanent index.lock deadlock after a crash | medium | partially | code-read | none | not taken | backlog |
| [#39656](https://github.com/anomalyco/opencode/issues/39656) V2 session: auto-revert leaves forked session without instruction checkpoint | low | no | code-read | none | not taken | backlog |

## TUI UX features

| Issue | Severity | Applies to v2 | Reproduced / verified | Existing PR/fix | Approach | Status |
|---|---|---|---|---|---|---|
| [#4283](https://github.com/anomalyco/opencode/issues/4283) Copy To Clipboard is not working | high | partially | reproduced in clipboard adapter test | PR #51657 (open (base: dev)); PR #41924 (closed (dev)); PR #12129 (open (dev, v1 era)) | Clipboard writes report "copied" only for a host write or OSC 52 with reported support; otherwise a warning with the tmux/terminal hint | done |
| [#13984](https://github.com/anomalyco/opencode/issues/13984) can not copy and paste in opencode CLI | medium | partially | code-read | PR #45758 (merged (v2)); PR #51657 (open (dev)) | Covered by the #4283 honest copy notice | done |
| [#26459](https://github.com/anomalyco/opencode/issues/26459) Clipboard copy fails in web-based VSCode terminals (code-server, GitHub Codespaces) | medium | partially | code-read | PR #50326 (open (dev)) | not taken | backlog |
| [#49288](https://github.com/anomalyco/opencode/issues/49288) Shift+Enter frequently submits unfinished prompts instead of inserting a newline, wasting tokens | medium | yes | code-read | PR #50326 (open (dev)) | not taken | backlog |
| [#4714](https://github.com/anomalyco/opencode/issues/4714) [FEATURE]: TUI - Search for and find string in session buffer | medium | yes | code-read | PR #36526 (closed (dev, auto-cleanup)); PR #34297 (closed (dev)); PR #4898 (closed (v1)) | not taken | backlog |
| [#6152](https://github.com/anomalyco/opencode/issues/6152) [FEATURE]: Session context usage (similar to /context in Claude) | medium | yes | code-read | PR #24210 (closed (dev)); PR #37052 (closed (dev)); PR #10576 (closed (v1)) | not taken | backlog |
| [#7957](https://github.com/anomalyco/opencode/issues/7957) [UX] Ctrl+C should not exit OpenCode - conflicts with universal copy shortcut | medium | partially | reproduced in selection keymap test | PR #45758 (merged (v2)) | With copy-on-select, Ctrl+C after a non-editor selection clears it and is consumed unless the focused terminal pane owns the selection | done |
| [#10490](https://github.com/anomalyco/opencode/issues/10490) [Feature Request] Add config option to disable copy-on-select behavior | low | no | code-read | PR #45758 (merged (v2)); PR #4996 / #10897 / #4793 (merged/closed (v1)) | not taken | backlog |
| [#9836](https://github.com/anomalyco/opencode/issues/9836) [FEATURE]: Allow to Shift + enter to edit in next line without enter | low | partially | code-read | PR #50326 (open (dev)); PR #23430 / #23378 (closed) | not taken | backlog |
| [#40826](https://github.com/anomalyco/opencode/issues/40826) [FEATURE]: Conversation outline / prompt navigation for long chats | low | partially | code-read | none | not taken | backlog |
| [#13003](https://github.com/anomalyco/opencode/issues/13003) [FEATURE]: Display token usage information in the TUI | low | partially | code-read | PR #42927 (closed (dev)) | not taken | backlog |
| [#51251](https://github.com/anomalyco/opencode/issues/51251) Context % uses limit.context instead of limit.input for split-window models | low | yes | reproduced in util/session test | PR #51250 (open (dev)) | Context % divides by limit.input when present, the window compaction uses | done |
| [#4821](https://github.com/anomalyco/opencode/issues/4821) [FEATURE]: Add ability to unqueue messages | low | no | code-read | PR #51124 (merged (v2)); PR #43083 (merged); PR #33247 / #26199 / #25760 / #5415 (closed (v1)) | not taken | backlog |
| [#25848](https://github.com/anomalyco/opencode/issues/25848) [FEATURE]: add session renaming | low | partially | reproduced in cli session-rename test | PR #45023 (merged (v2)); PR #47837 (merged (v2)); PR #50512 / #46915 (open/closed) | TUI /rename already in base; added `ocl session rename <id> <title>` | done |
| [#7846](https://github.com/anomalyco/opencode/issues/7846) [FEATURE]: Add /skills command to list and quick-invoke skills | low | partially | code-read | PR #29217 (open (dev)); PR #43537 (closed (dev)) | not taken | backlog |
| [#8751](https://github.com/anomalyco/opencode/issues/8751) [FEATURE]: Hot-reload agents, skills and commands. | low | no | code-read | PR #43538 (closed (dev)); PR #13409 (open (dev)); PR #39776 (merged) | not taken | backlog |
| [#27167](https://github.com/anomalyco/opencode/issues/27167) [FEATURE]: Add native session goals with /goal | low | yes | code-read | PR #45379 (merged then reverted (v2)); PR #49866 (merged (v2)); PR #27163 (open (dev)) | not taken | backlog |
