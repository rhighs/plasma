import type { ConfigHooksHandler } from "@supercode/client"
import { ConfigHooks } from "@supercode/schema/config/hooks"
import { isDeepEqual } from "remeda"
import { createSignal, Show } from "solid-js"
import { createStore } from "solid-js/store"
import { useTheme } from "../../context/theme"
import { get, type SearchEntry, type TabProps } from "./registry"
import { Menu, message, useGlobal, type Item } from "./mcp-hooks-form"

type Event = ConfigHooks.Event

const EVENTS: readonly Event[] = ConfigHooks.Event.literals

export const search: readonly SearchEntry[] = [
  {
    id: "hooks",
    tab: "hooks",
    group: "Hooks",
    label: "Hooks",
    description: "Shell commands run on workflow, task, tool, model and compaction events.",
    keywords: ["hook", ...EVENTS],
  },
  {
    id: "hooks.add",
    tab: "hooks",
    group: "Hooks",
    label: "Add hook",
    description: "Run a shell command when an event fires.",
    keywords: ["hook", "new", "command"],
  },
]

type Draft = { event: Event; command: string; matcher: string; timeout: string }
type Form = { idx?: number; draft: Draft }

const blank: Draft = { event: "BeforeTool", command: "", matcher: "", timeout: "" }

export function HooksTab(props: TabProps) {
  const theme = useTheme()
  const cfg = useGlobal()
  const [form, setForm] = createSignal<Form>()
  const [state, setState] = createStore({
    errors: {} as Record<string, string | undefined>,
    pending: false,
  })

  const handlers = (event: Event) => (get(cfg.global(), ["hooks", event]) ?? []) as readonly ConfigHooksHandler[]
  const project = (event: Event) => {
    const own = handlers(event)
    return cfg.entries
      .flatMap((e) => (e.type === "document" ? ((get(e.info, ["hooks", event]) ?? []) as ConfigHooksHandler[]) : []))
      .filter((h) => !own.some((g) => isDeepEqual(g, h)))
  }
  const summary = (h: ConfigHooksHandler) =>
    [h.matcher ? `matches ${h.matcher}` : "matches all", h.timeout ? `${h.timeout}ms` : ""].filter(Boolean).join(" · ")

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

  async function write(event: Event, list: readonly ConfigHooksHandler[]) {
    setState({ pending: true })
    await cfg
      .write({ hooks: { [event]: list.length ? list : null } })
      .then(close)
      .catch((err: unknown) => setState("errors", "save", message(err)))
      .finally(() => setState({ pending: false }))
  }

  function save() {
    const f = form()
    if (!f || state.pending) return
    const d = f.draft
    const command = d.command.trim()
    if (!command) return setState("errors", "command", "Command is required")
    const timeout = d.timeout.trim()
    const n = Number(timeout)
    if (timeout && (!Number.isInteger(n) || n <= 0))
      return setState("errors", "timeout", "Enter a positive number of milliseconds")
    const h: ConfigHooksHandler = {
      command,
      ...(d.matcher.trim() ? { matcher: d.matcher.trim() } : {}),
      ...(timeout ? { timeout: n } : {}),
    }
    const list = handlers(d.event)
    void write(d.event, f.idx === undefined ? [...list, h] : list.map((x, i) => (i === f.idx ? h : x)))
  }

  function remove() {
    const f = form()
    if (!f || f.idx === undefined || state.pending) return
    void write(
      f.draft.event,
      handlers(f.draft.event).filter((_, i) => i !== f.idx),
    )
  }

  const list = (): Item[] => [
    {
      key: "add",
      label: "+ Add hook…",
      value: "",
      description: search[1].description,
      run: () => open({ draft: blank }),
    },
    ...EVENTS.flatMap((event) => [
      ...handlers(event).map(
        (h, idx): Item => ({
          key: `${event}:${idx}`,
          group: event,
          label: h.command,
          value: summary(h),
          description: `Runs on ${event}. Enter to edit or remove.`,
          run: () =>
            open({
              idx,
              draft: {
                event,
                command: h.command,
                matcher: h.matcher ?? "",
                timeout: h.timeout ? String(h.timeout) : "",
              },
            }),
        }),
      ),
      ...project(event).map(
        (h, idx): Item => ({
          key: `${event}:p${idx}`,
          group: event,
          label: h.command,
          value: summary(h),
          badge: "from project",
          description: `Runs on ${event}. Defined in project config; edit it there.`,
        }),
      ),
    ]),
  ]

  const fields = (f: Form): Item[] => {
    const d = f.draft
    return [
      {
        key: "event",
        label: "Event",
        value: d.event,
        description:
          f.idx === undefined ? "Event that runs this hook. Enter cycles events." : "Event that runs this hook.",
        run:
          f.idx === undefined ? () => set("event", EVENTS[(EVENTS.indexOf(d.event) + 1) % EVENTS.length]) : undefined,
      },
      {
        key: "command",
        label: "Command",
        value: d.command || "unset",
        error: state.errors.command,
        description:
          "Shell command run with the event as JSON on stdin. Exit 2 blocks with stderr as the reason. Use {env:VAR} for secrets.",
        edit: d.command,
        submit: (v) => set("command", v),
      },
      {
        key: "matcher",
        label: "Matcher",
        value: d.matcher || "all",
        description: "Tool, agent or workflow name: an exact name, names separated by |, or a regular expression.",
        edit: d.matcher,
        submit: (v) => set("matcher", v),
      },
      {
        key: "timeout",
        label: "Timeout",
        value: d.timeout ? `${d.timeout}ms` : "30000ms",
        error: state.errors.timeout,
        description: "Milliseconds before the command is killed. Empty uses 30000.",
        edit: d.timeout,
        submit: (v) => set("timeout", v.trim()),
      },
      {
        key: "save",
        label: "Save",
        value: "",
        pending: state.pending,
        error: state.errors.save,
        description: "Write this hook to the global config.",
        run: save,
      },
      ...(f.idx === undefined
        ? []
        : [{ key: "remove", label: "Remove", value: "", description: "Delete this hook.", run: remove }]),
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
            sel={props.focus === "hooks.add" ? "add" : undefined}
            capture={props.capture}
            back={props.back}
          />
        }
      >
        {(f) => (
          <Menu
            title={f().idx === undefined ? "New hook" : `${f().draft.event} hook`}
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
