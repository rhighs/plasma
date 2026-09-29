# Built-in themes

supercode ships `darkened` (the default) and `brightened`, plus the collection below. The theme files live in `packages/tui/src/theme/assets/`. Every palette color comes from the upstream source listed for its theme. Hue steps other than the upstream color are blends of that color with the theme's own text or background. A diff background is the upstream value where the theme defines one, or a blend of the upstream color into the background (15–25%, as the Catppuccin style guide recommends) where it does not.

Configs that still name the removed `supercode-dark` and `supercode-light` themes load `darkened` and `brightened`.

## Sources

| Theme | Id | Mode | Palette source | License |
|---|---|---|---|---|
| Darkened | `darkened` | dark | owner's repo (`~/repos/darkened`) | — |
| Brightened | `brightened` | light | owner's repo (`~/repos/darkened`) | — |
| Ayu Dark | `ayu-dark` | dark | https://github.com/ayu-theme/ayu-colors (npm `ayu` 9.1.0), roles from https://github.com/ayu-theme/vscode-ayu | MIT |
| Ayu Light | `ayu-light` | light | same as Ayu Dark | MIT |
| Ayu Mirage | `ayu-mirage` | dark | same as Ayu Dark | MIT |
| Catppuccin Frappé | `catppuccin-frappe` | dark | https://github.com/catppuccin/palette, roles from https://github.com/catppuccin/catppuccin/blob/main/docs/style-guide.md | MIT |
| Catppuccin Latte | `catppuccin-latte` | light | same as Catppuccin Frappé | MIT |
| Catppuccin Macchiato | `catppuccin-macchiato` | dark | same as Catppuccin Frappé | MIT |
| Catppuccin Mocha | `catppuccin-mocha` | dark | same as Catppuccin Frappé | MIT |
| Dracula | `dracula` | dark | https://draculatheme.com/spec | MIT |
| Everforest Dark | `everforest-dark` | dark | https://github.com/sainnhe/everforest/blob/master/palette.md (medium) | MIT |
| Everforest Light | `everforest-light` | light | same as Everforest Dark | MIT |
| GitHub Dark | `github-dark` | dark | https://github.com/primer/primitives (`@primer/primitives` 11.10.0), roles from https://github.com/primer/github-vscode-theme | MIT |
| GitHub Light | `github-light` | light | same as GitHub Dark | MIT |
| Gruvbox Dark | `gruvbox-dark` | dark | https://github.com/morhetz/gruvbox (medium contrast) | MIT |
| Gruvbox Light | `gruvbox-light` | light | same as Gruvbox Dark | MIT |
| Kanagawa Wave | `kanagawa-wave` | dark | https://github.com/rebelot/kanagawa.nvim (`colors.lua`, `themes.lua`) | MIT |
| Monokai | `monokai` | dark | https://github.com/microsoft/vscode/tree/main/extensions/theme-monokai | MIT |
| Night Owl | `night-owl` | dark | https://github.com/sdras/night-owl-vscode-theme | MIT |
| Nightfox | `nightfox` | dark | https://github.com/EdenEast/nightfox.nvim (`palette/nightfox.lua`, `extra/nightfox`) | MIT |
| Nord | `nord` | dark | https://github.com/nordtheme/nord, roles from https://github.com/nordtheme/visual-studio-code | MIT |
| One Dark | `one-dark` | dark | https://github.com/atom/atom/tree/master/packages/one-dark-syntax, greys from https://github.com/joshdick/onedark.vim | MIT |
| One Light | `one-light` | light | https://github.com/atom/atom/tree/master/packages/one-light-syntax | MIT |
| Rosé Pine | `rose-pine` | dark | https://github.com/rose-pine/palette, roles from https://github.com/rose-pine/neovim | MIT |
| Rosé Pine Dawn | `rose-pine-dawn` | light | same as Rosé Pine | MIT |
| Rosé Pine Moon | `rose-pine-moon` | dark | same as Rosé Pine | MIT |
| Solarized Dark | `solarized-dark` | dark | https://github.com/altercation/solarized, roles from https://github.com/altercation/vim-colors-solarized | MIT |
| Solarized Light | `solarized-light` | light | same as Solarized Dark | MIT |
| Tokyo Night | `tokyo-night` | dark | https://github.com/folke/tokyonight.nvim (`extras/lua/tokyonight_night.lua`) | Apache-2.0 |
| Tokyo Night Day | `tokyo-night-day` | light | https://github.com/folke/tokyonight.nvim (`extras/lua/tokyonight_day.lua`) | Apache-2.0 |
| Tokyo Night Storm | `tokyo-night-storm` | dark | https://github.com/folke/tokyonight.nvim (`extras/lua/tokyonight_storm.lua`) | Apache-2.0 |

The original Monokai by Wimer Hazenberg has no explicit license, so its colors are taken from the MIT-licensed VS Code port. Tokyo Night Day exists only in folke's port; the Apache-2.0 license allows redistribution with attribution.

## Contrast

`packages/tui/test/theme/builtin.test.ts` checks every built-in: text on the background at 7:1 or more, muted text at 3:1 or more, and the selection text on the selection highlight at 4.5:1 or more. These themes are lower upstream, so the test applies a looser threshold instead of changing their colors:

| Theme | Check | Threshold | Reason |
|---|---|---|---|
| Brightened | selection | 3.3:1 | The owner's palette puts white on `purple.500`; its colors are kept as they are. |
| Tokyo Night Day | text | 4.5:1 | Upstream text `#3760bf` on `#e1e2e7` is 4.5:1. The selection uses those two colors reversed. |
| One Dark | text | 6.5:1 | Upstream text `#abb2bf` on `#282c34` is 6.6:1. |
| One Light | selection | 3.8:1 | The selection is the upstream blue `#4078f2` behind the `#fafafa` background color (3.9:1). |
| Solarized Dark | text, selection | 4.5:1, 4.3:1 | Solarized body text `base0` on `base03` is 4.75:1. The selection is Solarized's popup selection (`base2` on `base01`, 4.4:1). |
| Solarized Light | text, muted | 4:1, 2.9:1 | Body text `base00` on `base3` is 4.1:1, and the next quieter tone `base0` is 2.9:1. |
| Everforest Light | text | 5:1 | Upstream text `#5c6a72` on `#fdf6e3` is 5.2:1. The selection uses those two colors reversed, because every Everforest Light accent is under 3:1 against either one. |
| Ayu Light | text, selection | 6:1, 3.1:1 | Upstream text `#5c6166` on `#fcfcfc` is 6.1:1. The selection is ayu's own accent pair (`#7e4b01` on `#f29718`, 3.2:1). |

Where a theme's comment color is below 3:1 (Tokyo Night, One Dark, Nord), muted text uses the theme's next brighter upstream tone instead, and comments keep their upstream color. Nord's muted text is its VS Code placeholder color (`nord4` at 60%). Solarized Dark's muted text is `base00`, because `base01` is 2.8:1.
