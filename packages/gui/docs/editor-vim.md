# Editor Vim mode and cursor style

Both settings live under Settings, Chat, Editor and are stored per browser profile (`supercode.editor-vim`, `supercode.editor-cursor`). Changes apply to open editors without reloading.

## Vim mode

Off by default. Powered by `@replit/codemirror-vim` (MIT). It supports normal, insert and visual (character, line, block) modes, motions, operators, registers, `/` and `?` search, and undo (`u`) and redo (`Ctrl-r`). A mode line under the editor shows the current mode.

In normal and visual mode `Tab` and `Shift-Tab` do nothing instead of indenting. `Mod-s` still saves in every mode.

### Ex commands

- `:w`, `:write` save the file through the normal save path (format on save applies).
- The library's own Ex commands are available as shipped: `:s`, `:g`, `:d`, `:noh`, `:set`, `:map` and friends.
- `:q`, `:wq` and `:x` are not defined; closing a tab stays with the app.

## Cursor style

`Auto` keeps the editor default: a bar, and with Vim a block in normal and visual mode and a bar in insert mode. `Block`, `Bar` and `Underline` apply to every mode, with or without Vim. Vim's block cursor is measured per character, so it stays aligned over tabs and wide characters. Without Vim, block and underline are one `ch` wide. Blinking is disabled under `prefers-reduced-motion`.
