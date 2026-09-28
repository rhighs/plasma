import type { ConfigEntry, McpServer } from "@supercode/client"
import { createSignal, Show } from "solid-js"
import { createStore } from "solid-js/store"
import { useClient } from "../../context/client"
import { useData } from "../../context/data"
import { useTheme } from "../../context/theme"
import { override } from "./overrides"
import { get, type SearchEntry, type TabProps } from "./registry"
import { mask, Menu, message, pairs, quote, unpairs, useGlobal, words, type Item } from "./mcp-hooks-form"

export const search: readonly SearchEntry[] = [
  {
    id: "mcp",
    tab: "mcp",
    group: "Servers",
    label: "MCP servers",
    description: "Model Context Protocol servers: status, scope, enable, restart and edit.",
    keywords: ["mcp", "server", "tools", "restart"],
  },
  {
    id: "mcp.add",
    tab: "mcp",
    group: "Servers",
    label: "Add MCP server",
    description: "Add a local command or remote URL MCP server to the global config.",
    keywords: ["mcp", "server", "new", "local", "remote"],
  },
]

type Server = Record<string, unknown> & {
  type?: "local" | "remote"
  command?: string[]
  cwd?: string
  environment?: Record<string, string>
  url?: string
  headers?: Record<string, string>
  disabled?: boolean
}
type Draft = {
  name: string
  type: "local" | "remote"
  command: string[]
  cwd: string
  environment: Record<string, string>
  url: string
  headers: Record<string, string>
  disabled: boolean
}
type Form = { name?: string; edit: boolean; draft: Draft }

const blank: Draft = {
  name: "",
  type: "local",
  command: [],
  cwd: "",
  environment: {},
  url: "",
  headers: {},
  disabled: false,
}

export function fromClaude(name: string, entries: readonly ConfigEntry[]) {
  const docs = entries.filter((entry) => entry.type === "document")
  const compat = docs.findLast((entry) => get(entry, ["info", "compat"]) !== undefined)
  if (get(compat, ["info", "compat", "claude", "mcp"]) !== true) return false
  return !docs.some((entry) => get(entry, ["info", "mcp", "servers", name]) !== undefined)
}

function status(s: McpServer["status"] | undefined) {
  if (!s) return "not loaded"
  if (s.status === "connected") return "ready"
  if (s.status === "pending") return "starting…"
  if (s.status === "failed") return "failed"
  if (s.status === "needs_auth") return "sign in required"
  return "disabled"
}

export function McpTab(props: TabProps) {
  const theme = useTheme()
  const client = useClient()
  const data = useData()
  const cfg = useGlobal()
  const [form, setForm] = createSignal<Form>()
  const [state, setState] = createStore({
    errors: {} as Record<string, string | undefined>,
    pending: false,
    restarting: {} as Record<string, boolean | undefined>,
  })

  const live = () => data.location.mcp.server.list() ?? []
  const own = (name: string) => get(cfg.global(), ["mcp", "servers", name]) as Server | undefined
  const shadow = (name: string) =>
    override({ path: ["mcp", "servers", name], merge: "record" }, cfg.global(), cfg.entries)
  const names = () => {
    const set = new Set([
      ...Object.keys((get(cfg.global(), ["mcp", "servers"]) ?? {}) as object),
      ...live().map((s) => s.name),
    ])
    return [...set].toSorted((a, b) => {
      const pa = own(a) ? 0 : 1
      const pb = own(b) ? 0 : 1
      return pa - pb || a.localeCompare(b)
    })
  }
  const editable = (name: string) => !!own(name) && !shadow(name)

  function open(next: Form) {
    setState({ errors: {}, pending: false })
    setForm(next)
  }

  function close() {
    setForm(undefined)
    return true
  }

  function set<K extends keyof Draft>(key: K, val: Draft[K]) {
    const f = form()
    if (!f) return
    setState("errors", key, undefined)
    setForm({ ...f, draft: { ...f.draft, [key]: val } })
  }

  function edit(name: string) {
    const src = (own(name) ?? shadow(name)?.value ?? {}) as Server
    open({
      name,
      edit: editable(name),
      draft: {
        name,
        type: src.type ?? "local",
        command: src.command ?? [],
        cwd: src.cwd ?? "",
        environment: src.environment ?? {},
        url: src.url ?? "",
        headers: src.headers ?? {},
        disabled: src.disabled ?? false,
      },
    })
  }

  async function write(name: string, val: Server | null) {
    setState({ pending: true })
    await cfg
      .write({ mcp: { servers: { [name]: val } } })
      .then(close)
      .catch((err: unknown) => setState("errors", "save", message(err)))
      .finally(() => setState({ pending: false }))
  }

  function save() {
    const f = form()
    if (!f || state.pending) return
    const d = f.draft
    const name = d.name.trim()
    if (!name) return setState("errors", "name", "Name is required")
    if (!f.name && names().includes(name)) return setState("errors", "name", `Server "${name}" already exists`)
    if (d.type === "local" && !d.command.length) return setState("errors", "command", "Command is required")
    if (d.type === "remote" && !d.url.trim()) return setState("errors", "url", "URL is required")
    const prev = own(name)
    const base: Server = prev?.type === d.type ? { ...prev } : {}
    const next: Server =
      d.type === "local"
        ? { ...base, type: "local", command: d.command, cwd: d.cwd.trim(), environment: d.environment }
        : { ...base, type: "remote", url: d.url.trim(), headers: d.headers }
    next.disabled = d.disabled
    for (const k of ["cwd", "environment", "headers"] as const)
      if (next[k] === "" || (typeof next[k] === "object" && !Object.keys(next[k]).length)) delete next[k]
    if (!next.disabled) delete next.disabled
    void write(name, next)
  }

  function remove() {
    const f = form()
    if (!f?.name || state.pending) return
    void write(f.name, null)
  }

  async function restart(name: string) {
    if (state.restarting[name]) return
    setState("errors", "restart", undefined)
    setState("restarting", name, true)
    const input = { server: name, location: { directory: data.location.default().directory } }
    await client.api.mcp
      .disconnect(input)
      .then(() => client.api.mcp.connect(input))
      .catch((err: unknown) => setState("errors", "restart", message(err)))
      .finally(() => setState("restarting", name, undefined))
  }

  const list = (): Item[] => [
    {
      key: "add",
      label: "+ Add MCP server…",
      value: "",
      description: search[1].description,
      run: () => open({ edit: true, draft: blank }),
    },
    ...names().map((name): Item => {
      const s = live().find((x) => x.name === name)
      const claude = fromClaude(name, cfg.entries)
      const scope = claude ? "from Claude" : (s?.scope ?? (own(name) ? "global" : "project"))
      return {
        key: name,
        group: "Servers",
        label: name,
        value: `${state.restarting[name] ? "restarting…" : status(s?.status)} · ${scope}`,
        badge: shadow(name) ? "overridden by project" : undefined,
        description: editable(name)
          ? "Enter to edit, enable or disable, restart or remove."
          : claude
            ? "Imported read-only from Claude Code (~/.claude.json or .mcp.json). Enter to restart."
            : "Defined in project config; edit it there. Enter to view or restart.",
        run: () => edit(name),
      }
    }),
  ]

  const text = (f: Form, key: "name" | "cwd" | "url", label: string, description: string): Item => ({
    key,
    label,
    value: f.draft[key] || "unset",
    error: state.errors[key],
    description,
    ...(f.edit && (key !== "name" || !f.name) ? { edit: f.draft[key], submit: (v: string) => set(key, v.trim()) } : {}),
  })

  const record = (f: Form, key: "environment" | "headers", label: string, description: string): Item => ({
    key,
    label,
    value: mask(f.draft[key]),
    error: state.errors[key],
    description,
    ...(f.edit
      ? {
          edit: unpairs(f.draft[key]),
          submit: (v: string) => {
            const res = pairs(v)
            if (typeof res === "string") return setState("errors", key, res)
            set(key, res)
          },
        }
      : {}),
  })

  const fields = (f: Form): Item[] => {
    const d = f.draft
    const name = f.name
    return [
      text(f, "name", "Name", "Key under mcp.servers in the global config."),
      {
        key: "type",
        label: "Type",
        value: d.type,
        description: "local runs a command; remote connects to a URL.",
        run: f.edit && !name ? () => set("type", d.type === "local" ? "remote" : "local") : undefined,
      },
      ...(d.type === "local"
        ? [
            {
              key: "command",
              label: "Command",
              value: quote(d.command) || "unset",
              error: state.errors.command,
              description: 'Command and arguments, separated by spaces. Quote arguments with spaces: "my arg".',
              ...(f.edit ? { edit: quote(d.command), submit: (v: string) => set("command", words(v)) } : {}),
            },
            text(f, "cwd", "Working dir", "Directory the server runs in. Relative paths resolve from the workspace."),
            record(
              f,
              "environment",
              "Environment",
              "Variables as KEY=VALUE separated by spaces. Use {env:VAR} references instead of pasting secrets.",
            ),
          ]
        : [
            text(f, "url", "URL", "Remote MCP server URL."),
            record(
              f,
              "headers",
              "Headers",
              "Headers as KEY=VALUE separated by spaces; quote values with spaces. Use {env:VAR} references for tokens.",
            ),
          ]),
      {
        key: "disabled",
        label: "Disabled",
        value: d.disabled ? "yes" : "no",
        description: "Disabled servers stay in config but never start.",
        run: f.edit ? () => set("disabled", !d.disabled) : undefined,
      },
      ...(f.edit
        ? [
            {
              key: "save",
              label: "Save",
              value: "",
              pending: state.pending,
              error: state.errors.save,
              description: "Write this server to the global config.",
              run: save,
            },
          ]
        : []),
      ...(name && live().some((s) => s.name === name)
        ? [
            {
              key: "restart",
              label: "Restart",
              value: state.restarting[name] ? "restarting…" : status(live().find((s) => s.name === name)?.status),
              pending: !!state.restarting[name],
              error: state.errors.restart,
              description: "Disconnect and reconnect this server.",
              run: () => void restart(name),
            },
          ]
        : []),
      ...(name && editable(name)
        ? [
            {
              key: "remove",
              label: "Remove",
              value: "",
              description: "Delete this server from the global config.",
              run: remove,
            },
          ]
        : []),
    ]
  }

  return (
    <box flexGrow={1} minHeight={0}>
      <Show when={cfg.banner()}>
        {(msg) => (
          <text flexShrink={0} wrapMode="word" fg={theme.text.feedback.error.base}>
            {msg()}
          </text>
        )}
      </Show>
      <Show
        when={form()}
        fallback={
          <Menu
            items={list()}
            sel={props.focus === "mcp.add" ? "add" : undefined}
            capture={props.capture}
            back={props.back}
          />
        }
      >
        {(f) => (
          <Menu
            title={f().name ? `MCP server ${f().name}` : "New MCP server"}
            items={fields(f())}
            capture={props.capture}
            back={props.back}
            onBack={close}
          />
        )}
      </Show>
    </box>
  )
}
