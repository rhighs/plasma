# Theme and terminal tiers

The Rust TUI v1 ships one palette, **Console**, defined in `crates/plasma-tui/src/theme.rs`. The **Theme** row in `/settings` (typed `/theme` still works) picks its colour tier, not another palette, and stores the choice in `state.toml`; `auto` keeps the detection below. The client does not load custom theme files. On a light background the state and feedback roles take darker values (see [Light background](#light-background)). The 31 built-in themes of the earlier TypeScript client were removed with it.

Two independent tiers adapt Console to the terminal: a **colour tier** and a **glyph tier**. A tier changes only how a semantic role is painted. It never changes the layout: every tier keeps the same columns.

## Semantic roles

Colour carries state, with one exception: your own prompt has its own hue so it stays findable when you scroll back.

| Role (`TextRole`) | Truecolor | 16-colour | Used for |
|---|---|---|---|
| `Primary`, `User` | terminal foreground | terminal foreground | Body text. Drawn in the terminal's own foreground in every tier, so it reads on a light or a dark background |
| `ProseStrong` | `#a6d8e8` | light cyan | Bold Markdown prose in an answer, bold in every tier, so mono keeps the emphasis without colour. Inline code inside it keeps its own role. `#265d72` on a light background |
| `Prompt` | `#ff9436` | light red | The user's own prompt in the transcript, bold. `#a64400` on a light background |
| `Code` | terminal foreground | terminal foreground | Code outside a highlighted fence. Inside a fence the highlighter's plain text also uses the terminal foreground; only keywords, strings and other accent scopes keep a colour |
| `Dim` | `#8f95a3` | gray | Secondary text; reasoning (dim italic) |
| `Faint` | `#6d7482` | gray | Separators, key hints, help descriptions, paths. At least 3:1 on `#1e1e1e`, black and white |
| `Running`, `BarFill` | `#f0a842` | yellow | Work in progress; filled bar cells |
| `Waiting` | `#7aa7ff` | light blue | Waiting for input or a timer; a stream that is connecting |
| `Done` | `#5fd79a` | light green | Completed |
| `Failed` | `#f26d6d` | light red | Failed; context at 80 % or more |
| `Queued` | `#8b909c` | gray | Queued, ready or cancelled rows |
| `Blocked` | `#d98c5f` | magenta | A row that cannot start until something else finishes |
| `BarTrack` | `#5c6370` | dark gray | Empty bar cells (decoration only) |
| `OverlayBorder` | `#8b909c` | gray | The frame of a summoned overlay |
| `Info` | `#a6adbb` | gray | An informational status-line notice, such as the model the next session starts on |
| `SystemStats` | `#8f95a3` | gray | Host CPU, RAM and workspace disk readings in the status bar (escalating to `FeedbackWarning` / `FeedbackError` under load or low space) |
| `FeedbackWarning` | `#e5c07b` | light yellow | A warning, such as a retrying provider request |
| `FeedbackError` | `#ef6f6b` | light red | A failure outcome: a failed command notice, a rejected prompt, a lost (`offline`) stream |
| `Attention` | `#5fc8d8` | light cyan | The footer's `new output` marker while the view is scrolled or unfocused |
| `Match` | terminal foreground | terminal foreground | A search hit in the `/search` view; reversed in every tier, with no state hue |
| `MatchCurrent` | terminal foreground | terminal foreground | The hit the `/search` view is on; reversed, bold and underlined in every tier |
| `ComposerCommand` | `#7aa7ff` | light blue | A recognized slash command in the draft; bold in mono |
| `ComposerPaste` | `#a6adbb` | gray | A collapsed paste in the draft, `[Pasted text #1 +42 lines]`; italic in every tier |
| `ModeOn` | `#5fd79a` | light green | A mode that is on in a completion or settings row; bold in mono |
| `ModeValue` | `#a6adbb` | gray | The current value of a mode that is not a switch, such as the effort |
| `FormSelected` | `#7aa7ff` | light blue | The highlighted or picked choice and its marker, in forms, the palette and completion popups |
| `Injection` | `#c084fc` | magenta | The strip of text plasma injected, and a skill's `skill(name)` strip; `#7e22ce` on a light background, bold in mono |
| `PlasmaPurple` | `#a855f7` | light magenta | Ionized plasma purple for the morphing intro orb and live activity shimmer (`#6b21a8` on light) |
| `PlasmaGreen` | `#34e89e` | light green | Auroral plasma green for the morphing intro orb and live activity shimmer (`#047857` on light) |
| `PlasmaOrange` | `#ff7b29` | light red | Incandescent plasma orange for the morphing intro orb and live activity shimmer (`#c2410c` on light) |
| `PlasmaCore` | `#ffe29a` | light yellow | White-gold hot plasma core highlight (`#92400e` on light) |

`Theme::plasma_color` blends smoothly across `PlasmaPurple`, `PlasmaGreen`, `PlasmaOrange`, and `PlasmaCore` in `truecolor` and `256` (mapping to discrete roles in `16` and `None` in `mono`/`NO_COLOR`). The 16-colour fallback is chosen per role, not by RGB distance, because the muted Console colours are closer to grey than to their own hue. The 256-colour tier uses the nearest xterm-256 index (`nearest_256`).

## Colour tier

| Tier | Output |
|---|---|
| `truecolor` | 24-bit RGB |
| `256` | xterm-256 indices |
| `16` | The 16 ANSI colours |
| `mono` | No foreground colour; bold and italic stay, and `Faint`, `Dim`, `Queued` and the composer and overlay frames are dim |

`ColorTier::detect` uses the first rule that matches:

1. `PLASMA_COLOR` set to `truecolor` (or `24bit`, `rgb`), `256` (or `ansi256`), `16` (or `ansi`, `ansi16`), or `mono` (or `none`, `off`). An unknown value is ignored.
2. A non-empty `NO_COLOR` gives `mono`. Only colour is removed: bold and italic emphasis stay.
3. `TERM=dumb` gives `mono` in detection. The client refuses to start on `TERM=dumb`, though: it prints `TERM=dumb cannot run the interactive client …` and exits before it touches the terminal (`terminal::require_capable`).
4. `COLORTERM` containing `truecolor` or `24bit` gives `truecolor`.
5. `TERM` containing `truecolor` or `24bit` gives `truecolor`; `TERM` containing `256` gives `256`.
6. Anything else, including no `TERM`, `xterm`, `screen` and `vt100`, gives `16`. Truecolor is used only when the terminal reports it.

Under tmux, an unset `COLORTERM` is read from tmux's client features: the `RGB` feature counts as `truecolor`.

The command-line outputs (`plasma doctor`, `sessions`, `trace`) follow the same rule with plain 16-colour codes and no palette; see [CLI colour](cli.md#colour-in-command-output).

## Glyph tier

| Tier | Rule, bar | Check, cross | Bullet, arrow, cursor | Separator, ellipsis, overflow |
|---|---|---|---|---|
| `blocks` | `─` `━` | `✓` `✗` | `•` `›` `█` | `·` `…` `→` |
| `ascii` | `-` `=` | `+` `x` | `-` `>` `_` | `-` `~` `>` |

`GlyphTier::detect`: `PLASMA_GLYPHS=ascii` or `PLASMA_GLYPHS=blocks` wins. Otherwise `TERM=dumb`, `TERM=linux`, a `vt100`-style `TERM`, or a locale that is not UTF-8 gives `ascii`. The locale is the first non-empty of `LC_ALL`, `LC_CTYPE` and `LANG`, so `C` and `POSIX` give `ascii` and `C.UTF-8` gives `blocks`. Everything else, including an unset locale, gives `blocks`.

Assistant text and fenced code blocks wrap up to 120 columns (`PROSE_WIDTH`), while tables use the available width. `#` and `##` headings left-align on the prose rail with a trailing rule, `> [!NOTE]` and `> **Note**` quotes draw as callout boxes (Note, Tip, Important, Warning, Caution), inline code sits on a background (none in mono), and task lists draw `☐`/`☑` (`[ ]`/`[x]` in `ascii`).

Links are clickable OSC 8 hyperlinks, with the host shown beside the text so a link never hides where it goes. `PLASMA_HYPERLINKS=on` or `off` wins; under tmux, an unset `PLASMA_HYPERLINKS` turns links on when tmux's client features include `hyperlinks`; otherwise Terminal.app, tmux, screen, `TERM=dumb` and `TERM=linux` show the full URL instead.

![ASCII tier](screenshots/ascii.png)

## Theme names in `[tui]`

`theme.name` is accepted and mapped to Console (`Theme::from_config`). Every name gives the same palette, including the old ids (`darkened`, `brightened`, `catppuccin-mocha`, `tokyo-night`, `plasma-dark`, …) and names that never existed. The name is never rejected, so an old theme name starts without a warning. Only the environment changes the tiers.

## Light background

`light_background` decides once at startup. `PLASMA_BACKGROUND=light` or `dark` wins; otherwise the background index of `COLORFGBG` (`fg;bg`, set by rxvt, Konsole and some iTerm2 profiles) is light when it is `7` or `15`. Without either the background counts as dark: the client does not query the terminal for its colour.

On a light background every state, feedback, and plasma emission role (`Running`, `Waiting`, `Done`, `Failed`, `Warning`, `FeedbackWarning`, `FeedbackError`, `Blocked`, `Attention`, `Info`, `Thinking`, `Prompt`, `ProseStrong`, `Dim`, `PlasmaPurple`, `PlasmaGreen`, `PlasmaOrange`, `PlasmaCore`, the diff roles) takes a darker value with at least 4.5:1 on white (`TextRole::light_rgb`), and the empty bar track a light grey. The 16-colour tier swaps each bright colour for its normal one and gray for dark gray. Code fences use the `InspiredGitHub` palette instead of `base16-ocean.dark`.

## Deferred

- Detecting the background with an OSC 11 query.
- Custom theme files and a theme picker.
- Per-role overrides.

## Changing the palette

Add a semantic role to `TextRole` with its RGB value and its 16-colour fallback, then use the role in a component. Do not reuse a role because its colour looks right. `crates/plasma-tui/tests/theme.rs` and `crates/plasma-tui/tests/tiers.rs` cover the roles, the fallbacks and the tier detection; run `cargo test -p plasma-tui` after a change.

Set `PLASMA_THEME_BACKGROUND=opaque` to paint the TUI viewport with an opaque
Console background; by default it uses the terminal background. The background
follows the light/dark setting and the selected colour tier. Mono and `NO_COLOR`
retain the terminal background. Inline transcript rows already written to the
terminal scrollback retain the terminal background.
