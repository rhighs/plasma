# Skills, commands and other agents

## Where skills load from

Lowest to highest precedence. A later skill with the same directory name replaces an earlier one.

| Scope   | Source                                                                   | Default |
| ------- | ------------------------------------------------------------------------ | ------- |
| global  | enabled Claude Code plugins (`<installPath>/skills`), `~/.claude/skills` | off     |
| global  | `~/.config/opencode/skill`, `~/.config/opencode/skills`                  | on      |
| global  | `~/.config/agents/skills`, `~/.agents/skills`                            | on      |
| global  | `~/.config/supercode/skill(s)`, `skills` paths in the global config      | on      |
| project | `<dir>/.claude/skills` for the project and each parent                   | off     |
| project | `<dir>/.opencode/skill(s)`                                               | on      |
| project | `<dir>/.agents/skills`                                                   | on      |
| project | `<dir>/.supercode/skill(s)`, `skills` paths in project config            | on      |

Other harness roots, such as Codex (`~/.codex/skills`) or a second account's profile, load when listed under `skills` in the global or project config; `~` expands to the home directory. Symlinked roots and skills resolve to their real path and are loaded once, so a link loop cannot repeat or escape a root. `GET /api/skill/root` reports every consulted source as `loaded`, `missing`, `unreadable` or `unavailable` with its skill count, and the desktop Skills page lists them. Supercode never installs plugins or copies skills between accounts.

`~/.config` is the XDG config home, the parent of the supercode config directory. Each `SKILL.md` needs `name` and `description` frontmatter; other spec fields (`license`, `allowed-tools`, `compatibility`, `metadata`) are accepted and ignored. `metadata.supercode/autoinvoke: false` hides a skill from automatic invocation.

Commands follow the same scope order: OpenCode `command(s)/*.md` and, when enabled, Claude Code `~/.claude/commands`, `<project>/.claude/commands` and plugin `commands/` load below supercode's own `command(s)` directories. A Claude `model:` alias such as `sonnet` is dropped because it is not a provider/model reference.

## `supercode skills`

| Command                                   | What it does                                                                                 |
| ----------------------------------------- | -------------------------------------------------------------------------------------------- |
| `install <source> [-g] [-s name...] [-y]` | Clone or read the source, pick skills, copy them to `./.agents/skills` or `~/.agents/skills` |
| `list [-g]`                               | List project and global skills in those two stores                                           |
| `remove <name> [-g]`                      | Delete one installed skill and its lock entry                                                |

Sources: `owner/repo`, `owner/repo/path`, `owner/repo@skill`, `https://github.com/owner/repo/tree/<ref>/<path>`, any git URL (`git@…`, `ssh://…`, `https://….git`, `file://…`), each with an optional `#ref`, or a local path. Git sources are shallow-cloned with the system `git`; nothing from the repository is executed, and symlinks that point outside it are not copied.

Discovery matches `npx skills add`: a root `SKILL.md` wins; otherwise `skills/`, `skills/.curated|.experimental|.system/` and the agent directories (`.agents/skills`, `.claude/skills`, `.opencode/skills`, …) up to three levels deep, plus paths in `.claude-plugin/marketplace.json` or `plugin.json`, then a recursive search. Skills with `metadata.internal: true` are hidden unless requested by name or `INSTALL_INTERNAL_SKILLS=1`.

With several skills and no `--skill`, `install` asks which to install in a terminal and fails otherwise; `-y` installs all of them. It refuses to replace an existing skill that differs and came from another source unless `--force` or `-y` is given. Project installs record `skills-lock.json`; global installs from git record `$XDG_STATE_HOME/skills/.skill-lock.json` or `~/.agents/.skill-lock.json`, the same files `npx skills` maintains.

Only skills are installed: `npx skills` defines no agent-agnostic layout for commands.

## Claude Code

Both switches default to off and live under Settings → Agent → Claude Code:

```jsonc
{ "compat": { "claude": { "skills": true, "mcp": true } } }
```

- `skills`: loads the Claude skill and command directories above, plus plugins that `~/.claude/plugins/installed_plugins.json` lists and `enabledPlugins` in `~/.claude/settings.json` or the project's `.claude/settings(.local).json` turns on.
- `mcp`: loads servers from `~/.claude.json` (`mcpServers`, then `projects[<dir>].mcpServers`) and the project's `.mcp.json` servers that Claude Code approved (`enabledMcpjsonServers`, `enableAllProjectMcpServers`). `${VAR}` and `${VAR:-default}` expand from the server's environment. Servers named in `disabledMcpServers` start disabled. Supercode's own servers win a name clash. Imported servers show as `from Claude` in the MCP settings tab and are read-only. Edits to `~/.claude.json` apply on the next config reload.

Supercode never writes Claude Code's files.
