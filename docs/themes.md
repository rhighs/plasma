# Theme and terminal tiers

Plasma ships one built-in palette, **Console**, defined in `crates/plasma-tui/src/theme.rs`. Changing **Theme** in `/settings` selects a color capability tier (`auto`, `truecolor`, `256`, `16`, or `mono`) and persists it in `state.toml`. Custom theme files are unsupported. On light backgrounds, state, feedback, and plasma emission roles switch to darker high-contrast values (see [Light background](#light-background)).

Console adapts along two independent axes: a **color tier** and a **glyph tier**. Tiers affect styling and symbols only; column alignment and layout stay identical across every combination.

## Semantic roles

Color communicates state rather than identity, with one practical exception: your own prompts use a warm accent so you can spot them quickly while scrolling.

| Role (`TextRole`) | Truecolor (dark) | 16-color | Usage |
| --- | --- | --- | --- |
| `Primary`, `User` | terminal default | terminal default | Body prose rendered in the terminal's foreground on light or dark backgrounds. |
| `ProseStrong` | `#a6d8e8` | light cyan | Bold Markdown text (`#265d72` on light). Stays bold in mono. Inline code inside bold keeps its own role. |
| `Link` | `#829bff` | light blue | Underlined links (`#4338ca` on light). |
| `Prompt` | `#ff9436` | light red | User prompts in the transcript, bold (`#a64400` on light). |
| `Code` | terminal default | terminal default | Plain code and unaccented tokens inside fenced blocks; syntax highlighting only colors accent scopes. |
| `InlineCode` | `#268b99` | cyan | Inline Markdown code (`#0d6e7d` on light). Background fill applies only when `PLASMA_THEME_BACKGROUND=opaque` (omitted in mono). |
| `Dim` | `#8f95a3` | gray | Secondary metadata and reasoning text (dim, not italic; `#5f6672` on light; dim in mono). |
| `Faint` | `#6d7482` | gray | Separators, key hints, help text, and paths (at least 3:1 contrast on `#1e1e1e`, black, and white; dim in mono). |
| `Running` | `#f0a842` | yellow | Active work (`#a35c00` on light). |
| `ResumedRunning` | `#c2a4ff` | light magenta | Active resumed subagent tasks (`#6a3eab` on light). |
| `Waiting` | `#7aa7ff` | light blue | Pending user input, timers, queued resource-governor shells, or connecting streams (`#2f62c9` on light; bold in mono). |
| `Done` | `#5fd79a` | light green | Completed work (`#1a7f4b` on light). |
| `Failed`, `Error` | `#f26d6d` | light red | Failures and context usage above 90% (`#c0362f` on light; bold in mono). |
| `Warning` | `#e5c07b` | light yellow | Warnings and context usage above 70% (`#8a6100` on light). |
| `Queued` | `#8b909c` | gray | Queued, pending, or cancelled rows (`#5f6672` on light; dim in mono). |
| `Blocked` | `#d98c5f` | magenta | Work blocked on another dependency (`#9a4a1f` on light). |
| `ComposerBorder` | `#8b909c` | gray | Borders around the composer and dialogs (`#5f6672` on light; dim in mono). |
| `Info` | `#a6adbb` | gray | Status notices such as the model selected for the next session (`#5b6270` on light). |
| `SystemStats` | `#8f95a3` | gray | Baseline color for status-bar CPU, RAM, disk, and governor readouts (escalating to `FeedbackWarning` or `FeedbackError` under load or low free space; `#5f6672` on light; dim in mono). |
| `FeedbackWarning` | `#e5c07b` | light yellow | Non-fatal warnings, provider retries, and elevated host resource pressure (`#8a6100` on light). |
| `FeedbackError` | `#ef6f6b` | light red | Command failures, rejected prompts, offline state, and critical host resource pressure (`#c0362f` on light; bold in mono). |
| `Attention` | `#5fc8d8` | light cyan | Footer `new output` badge when scrolled back or unfocused (`#00788a` on light). |
| `SandboxBorder` | `#7aa7ff` | light blue | Input outline and sandbox image in the status bar (`#2f62c9` on light; bold in mono, where the `SANDBOX` label identifies the mode). |
| `ComposerCommand` | `#7aa7ff` | light blue | Recognized slash commands inside the composer (`#2f62c9` on light; bold in mono). |
| `ComposerPaste` | `#a6adbb` | gray | Collapsed paste pills such as `[Pasted text #1 +42 lines]` (italic in every tier; `#5b6270` on light). |
| `ModeOn` | `#5fd79a` | light green | Enabled toggle states in completions and `/settings` (`#1a7f4b` on light; bold in mono). |
| `ModeValue` | `#a6adbb` | gray | Current value of a multi-value setting (`#5b6270` on light). |
| `FormSelected`, `Selected` | `#7aa7ff` | light blue | Highlighted or selected options in forms, popups, `/settings`, and overlays (`#2f62c9` on light; `Selected` is bold in mono). |
| `Injection` | `#c084fc` | magenta | Kernel-injected reminders and `skill(name)` strips (`#7e22ce` on light; bold in mono). |
| `CommandPrompt` | `#5fd7d8` | cyan | Shell `$` prompt markers, `bg` badges, and running background shell indicators (`#00788a` on light; bold in mono). |
| `AgentName` | `#7ab3ff` | light blue | Subagent labels such as task and checklist headers (`#2f62c9` on light). |
| `Effort(0..=5)` | `#8b909c`, `#6fd39a`, `#7aa7ff`, `#b39df2`, `#e9a13b`, `#ef6f6b` | gray, light green, light blue, light magenta, yellow, light red | Status-bar reasoning effort badges (`none`/`off`, `minimal`, `low`, `medium`, `high`, `xhigh`/`max`). Light-theme values (`#5f6672`, `#1a7f4b`, `#2f62c9`, `#6a3eab`, `#a35c00`, `#c0362f`) each meet >= 4.5:1 contrast on white. |
| `PlasmaPurple` | `#b44cff` | light magenta | Ionized plasma purple for the animated top orb and shimmer (`#6b21a8` on light). |
| `PlasmaGreen` | `#22f2a2` | light green | Auroral plasma green for the orb and shimmer (`#047857` on light). |
| `PlasmaOrange` | `#ff7a24` | light red | Incandescent plasma orange for the orb and shimmer (`#c2410c` on light). |
| `PlasmaCore` | `#fff0c2` | light yellow | White-gold core highlight in the orb (`#92400e` on light). |

`Theme::plasma_color` interpolates smoothly across `PlasmaPurple`, `PlasmaGreen`, `PlasmaOrange`, and `PlasmaCore` in `truecolor` and `256` modes, stepping to discrete ANSI roles in `16` and uncolored styling in `mono`/`NO_COLOR`. The 16-color mapping is hand-picked per role rather than Euclidean RGB distance so muted hues stay distinct from gray. The 256-color tier maps to the closest xterm-256 index (`nearest_256`).

## Color tier

| Tier | Rendering |
| --- | --- |
| `truecolor` | 24-bit RGB foreground colors. |
| `256` | Nearest xterm-256 palette index. |
| `16` | Standard 16 ANSI colors. |
| `mono` | No foreground color; bold and italic remain (`Selected`, `ComposerCommand`, `CommandPrompt`, `ModeOn`, `Injection`, `SandboxBorder`, `FeedbackError`, `Error`, `Failed`, and `Waiting` render bold; `Faint`, `Dim`, `SystemStats`, `Queued`, and `ComposerBorder` render dim). |

`ColorTier::detect` evaluates rules in priority order:

1. `PLASMA_COLOR` set to `truecolor` (`24bit`, `rgb`), `256` (`ansi256`), `16` (`ansi`, `ansi16`), or `mono` (`none`, `off`). Unrecognized values are ignored.
2. Non-empty `NO_COLOR` selects `mono` while preserving bold and italic emphasis.
3. `TERM=dumb` detects `mono` (interactive startup refuses `TERM=dumb` with an error before touching the terminal).
4. `COLORTERM` containing `truecolor` or `24bit`, a non-empty `WT_SESSION`, or known truecolor `TERM_PROGRAM` values (`iTerm.app`, `ghostty`, `wezterm`, `vscode`, `hyper`, `warp`, `rio`) select `truecolor`.
5. `TERM` containing `truecolor` or `24bit`, ending in `-direct`, or matching modern truecolor terminals (`xterm-ghostty`, `xterm-kitty`, `alacritty`, `foot`, `foot-extra`, `wezterm`, `rio`, `contour`, `mintty`) selects `truecolor`; `TERM` containing `256` selects `256`.
6. Anything else (unset `TERM`, `xterm`, `screen`, `vt100`) falls back safely to `16`.

Inside tmux, if `COLORTERM` is unset, Plasma checks tmux client features and enables `truecolor` when `RGB` is present.

CLI subcommands share the same environment checks with plain 16-color output. See [command output color](cli.md#command-output-color).

## Glyph tier

| Tier | Rule / heavy rule | Check / cross | Bullet / arrow / cursor | Separator / overflow | Spinner |
| --- | --- | --- | --- | --- | --- |
| `blocks` | `─` `━` | `●` `●` (`×` in `mono`) | `•` `›` `█` | `·` `→` | `● ◉ ◎ ○` |
| `ascii` | `-` `=` | `*` `x` | `-` `>` `_` | `-` `>` | `* O o .` |

`GlyphTier::detect` honors `PLASMA_GLYPHS=ascii` or `blocks` first. Otherwise `TERM=dumb`, `TERM=linux`, DEC `vt*` terminals, or a non-UTF-8 locale (first non-empty of `LC_ALL`, `LC_CTYPE`, `LANG`, such as `C` or `POSIX`) select `ascii`. UTF-8 locales and unset locales use `blocks`.

Markdown prose and code fences wrap up to 120 columns (`PROSE_WIDTH`), while tables expand to the viewport width. `#` and `##` headings align on the left prose rail with a trailing rule, `> [!NOTE]` / `> **Note**` blocks render as callout boxes, inline code uses `InlineCode` foreground and paints a background only when `PLASMA_THEME_BACKGROUND=opaque` (omitted in mono), and task lists use `☐`/`☑` (`[ ]`/`[x]` in ASCII).

Hyperlinks emit clickable OSC 8 sequences with the hostname displayed beside the label so link targets stay visible. `PLASMA_HYPERLINKS=on|off` overrides auto-detection; under tmux, links enable automatically when tmux reports the `hyperlinks` client feature; otherwise Terminal.app, tmux, screen, `TERM=dumb`, and `TERM=linux` print the full URL inline.

## Light background

Background polarity is decided once at startup. `PLASMA_BACKGROUND=light` or `dark` takes precedence; otherwise Plasma reads `COLORFGBG` (`fg;bg`) and treats background indices `7` and `15` as light. Without either signal, Plasma assumes a dark background and avoids querying the terminal with OSC 11.

On light backgrounds, all state, feedback, diff, `Effort(0..=5)`, and plasma emission roles switch to darker colors meeting at least 4.5:1 contrast against white (`TextRole::light_rgb`), the 16-color tier maps bright variants down to standard colors, and code fences switch from `base16-ocean.dark` to `InspiredGitHub`.

## Background fill

By default, Plasma leaves cells transparent so the terminal's own background shows through. Set `PLASMA_THEME_BACKGROUND=opaque` to paint an opaque Console backdrop matching the active light/dark polarity and color tier. `mono` and `NO_COLOR` always preserve the terminal background, and inline rows already written to native scrollback keep the terminal background.

## Not implemented

- Automatic OSC 11 terminal background detection.
- Custom theme files or multi-palette switching.
- Per-role color overrides.

## Adding or updating roles

Define a new semantic variant in `TextRole` with dark RGB, light RGB, and 16-color fallback values instead of repurposing an unrelated role for its hue. Run `cargo test -p plasma-tui` afterward to verify role coverage, contrast checks, and tier detection (`tests/theme.rs`).
