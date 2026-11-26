# Session insights

Three read-only commands show where past sessions spent their tokens. They read `~/.local/share/plasma/store/` without blocking active sessions, so they work while `plasma` runs. Each takes `--json` for the full data; text mode is a short summary.

| Command | Shows |
|---|---|
| `plasma sessions [--limit <n>]` | Sessions newest first (20 by default): id, age, outcome, steps, tool calls, input, output and cached tokens, cost, active time, title and directory. Subagent sessions name their parent. |
| `plasma trace <id\|last>` | One session turn by turn. Each step has its model, tokens, cost, step time and model time; each tool call has its arguments, argument and output bytes, status, exit code, time and permission asks with their replies. Prompts and final answers are cut to 300 characters in text mode. Subagent sessions follow, indented. `last` is the newest top-level session; an id prefix works when it is unique. |
| `plasma insights [--since 7d] [--dir <path>]` | Aggregates over the sessions updated in the window (`m`, `h`, `d`, `w`; default `7d`) and below `--dir`, each with its token impact. |

`insights` reports:

- **prefix**: the first-request prefix (system prompt and tool specs) for the current directory, times the number of steps, as a share of all prompt tokens.
- **cache hit**: cached prompt tokens as a share of all prompt tokens.
- **steps/turn**: the average number of model calls per prompt.
- **repeated identical calls**: the same tool with the same arguments more than once in a session, such as one file read twice; the repeats' output tokens are the waste.
- **largest tool outputs** and **tools by output tokens**.
- **repeated failures**: a tool and arguments that failed (error status or non-zero exit) more than once.
- **unfinished turns**: turns that ended `max_steps`, `interrupted`, `failed`, `length` or `denied`, with the tokens they spent.

Token figures for tool output are estimates: bytes / 4. Prompt tokens are `input + cache_read + cache_write` as the provider reported them in `step.finished`.

## Limits

- Time to first token is not recorded: text deltas are live-only events. `model_ms` is the time from the step start to the first durable part, which is the whole model stream.
- A step that fails or is interrupted records no usage, so its tokens are missing from every total.
- Tool time runs from the end of the previous call in the same step and includes waiting for a permission reply.

## `harness-optimizer`

The built-in `harness-optimizer` subagent runs these commands, reads the prompt layers in effect (`plasma config`, `plasma config --prompt`) and, inside the plasma repository, the built-in prompt and tool descriptions, then proposes edits ranked by tokens saved per session. It applies only the edits you approve. Ask for it by name, for example "use the harness-optimizer agent on the last week".
