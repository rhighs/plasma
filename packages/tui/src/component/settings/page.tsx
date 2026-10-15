import { InputRenderable, ScrollBoxRenderable } from "@opentui/core"
import { isConfigGlobalInvalidError, type JsonValue } from "@supercode/client"
import fuzzysort from "fuzzysort"
import { isDeepEqual } from "remeda"
import { batch, createMemo, createSignal, For, onCleanup, onMount, Show, untrack, type Component } from "solid-js"
import { createStore, unwrap } from "solid-js/store"
import { useConfig } from "../../config"
import { useClient } from "../../context/client"
import { useData } from "../../context/data"
import { Keymap } from "../../context/keymap"
import { useRoute, useRouteData } from "../../context/route"
import { useTheme } from "../../context/theme"
import { useDialog } from "../../ui/dialog"
import { useToast } from "../../ui/toast"
import { HooksTab, search as hooksSearch } from "./hooks"
import { KeysTab, search as keysSearch } from "./keys"
import { McpTab, search as mcpSearch } from "./mcp"
import { badge, override } from "./overrides"
import { ProvidersTab, search as providersSearch } from "./providers/tab"
import {
  display,
  titles,
  values,
  type Ctx,
  type SearchEntry,
  type Setting,
  type Tab,
  type TabID,
  type TabProps,
} from "./registry"
import { entries as serverEntries } from "./registry-server"
import { entries as tuiEntries } from "./registry-tui"
import { Rail, Row } from "./rows"
import { TabBar } from "./tab-bar"

const all: readonly Setting[] = [...tuiEntries, ...serverEntries]
const tab = (id: TabID): Tab => ({ id, title: titles[id], entries: all.filter((s) => s.tab === id) })

export const TABS: readonly Tab[] = [
  tab("general"),
  tab("appearance"),
  tab("models"),
  { id: "providers", title: titles.providers, render: ProvidersTab, search: providersSearch },
  tab("agent"),
  tab("workflows"),
  { id: "hooks", title: titles.hooks, render: HooksTab, search: hooksSearch },
  { id: "mcp", title: titles.mcp, render: McpTab, search: mcpSearch },
  { id: "keys", title: titles.keys, render: KeysTab, search: keysSearch },
]

export function searchable(tabs: readonly Tab[] = TABS): SearchEntry[] {
  return tabs.flatMap((t) => ("entries" in t ? t.entries : t.search))
}

export function openSettings(route: ReturnType<typeof useRoute>, focus?: string) {
  const cur = route.data
  route.navigate({ type: "settings", focus, back: cur.type === "settings" ? cur.back : structuredClone(unwrap(cur)) })
}

const CYCLE_MAX = 5

export function SettingsPage(props: { tabs?: readonly Tab[] }) {
  const tabs = () => props.tabs ?? TABS
  const route = useRoute()
  const params = useRouteData("settings")
  const config = useConfig()
  const client = useClient()
  const data = useData()
  const theme = useTheme()
  const toast = useToast()
  const dialog = useDialog()
  const keymap = Keymap.use()
  const [global, setGlobal] = createSignal<{ readonly [key: string]: JsonValue }>({})
  const [store, setStore] = createStore({
    tab: 0,
    sel: {} as Record<string, number>,
    hit: 0,
    query: "",
    edit: undefined as { id: string; text: string } | undefined,
    sub: undefined as { id: string; idx: number } | undefined,
    screen: undefined as string | undefined,
    pending: {} as Record<string, { value: unknown } | undefined>,
    errors: {} as Record<string, string | undefined>,
    banner: undefined as string | undefined,
    capture: false,
    focus: undefined as string | undefined,
  })
  const ctx: Ctx = {
    get tui() {
      return config.data
    },
    get entries() {
      return data.location.config.list() ?? []
    },
    get global() {
      return global()
    },
    update: config.update,
    get api() {
      return client.api
    },
    openDialog: (render) => dialog.replace(render),
  }
  let search: InputRenderable | undefined
  let scroll: ScrollBoxRenderable | undefined
  let tabBack: (() => boolean) | undefined
  let screenBack: (() => boolean) | undefined

  onCleanup(keymap.mode.push("settings"))

  onMount(() => {
    void refresh()
    if (params.focus) jump(params.focus)
  })

  const cur = () => tabs()[store.tab]
  const rows = () => {
    const t = cur()
    return "entries" in t ? t.entries : []
  }
  const custom = () => {
    const t = cur()
    return "render" in t ? t.render : undefined
  }
  const idx = () => Math.min(store.sel[cur().id] ?? 0, Math.max(0, rows().length - 1))
  const setting = () => rows()[idx()]
  const groups = () => [...new Set(rows().map((s) => s.group))]
  const shown = () => rows().filter((s) => s.group === setting()?.group)
  const width = () => Math.min(24, Math.max(8, ...rows().map((s) => s.label.length)))
  const sub = () => (store.sub ? rows().find((s) => s.id === store.sub?.id) : undefined)
  const screen = () => (store.screen ? rows().find((s) => s.id === store.screen) : undefined)

  const hits = createMemo(() => {
    const q = store.query.trim()
    if (!q) return []
    const order = tabs().map((t) => t.id)
    return fuzzysort
      .go(q, searchable(tabs()), {
        keys: ["label", (e) => e.keywords?.join(" ") ?? "", "description"],
        scoreFn: (r) => Math.max(r[0].score, r[1].score * 0.9, r[2].score * 0.7),
        threshold: 0.4,
      })
      .map((r) => r.obj)
      .toSorted((a, b) => order.indexOf(a.tab) - order.indexOf(b.tab))
  })
  const grouped = createMemo(() =>
    tabs()
      .map((t) => ({ tab: t, hits: hits().filter((h) => h.tab === t.id) }))
      .filter((g) => g.hits.length > 0),
  )
  const focused = (): SearchEntry | undefined => (store.query ? hits()[store.hit] : setting())

  const value = (s: Setting) => {
    const p = store.pending[s.id]
    return p ? p.value : s.read(ctx)
  }
  const overridden = (s: Setting) => override(s, global(), ctx.entries)
  const listing = () =>
    !store.edit && !store.capture && !store.screen && (!!store.query || !!store.sub || rows().length > 0)

  function refresh() {
    data.location.config.invalidate()
    return Promise.all([client.api.config.global().then(setGlobal), data.location.config.sync()]).catch(fail)
  }

  function fail(err: unknown) {
    if (isConfigGlobalInvalidError(err)) {
      setStore("banner", `Global config is invalid (${err.file}): ${err.message}`)
      return
    }
    toast.error(err)
  }

  async function commit(s: Setting, next: unknown) {
    if (!s.write || store.pending[s.id]) return
    batch(() => {
      setStore("errors", s.id, undefined)
      setStore("pending", s.id, { value: next })
    })
    await s
      .write(ctx, next)
      .then(async () => {
        if (s.source !== "server") return
        setStore("banner", undefined)
        await refresh()
      })
      .catch((err: unknown) => {
        if (isConfigGlobalInvalidError(err))
          setStore("banner", `Global config is invalid (${err.file}): ${err.message}`)
        setStore("errors", s.id, err instanceof Error ? err.message : String(err))
      })
      .finally(() => setStore("pending", s.id, undefined))
  }

  function refocus() {
    if (search && !search.isDestroyed) search.focus()
  }

  function clearSearch() {
    if (search) search.value = ""
    batch(() => {
      setStore("query", "")
      setStore("hit", 0)
    })
  }

  function jump(id: string) {
    const target = tabs().findIndex((t) => ("entries" in t ? t.entries : t.search).some((e) => e.id === id))
    if (target < 0) return
    const t = tabs()[target]
    batch(() => {
      setStore("tab", target)
      if ("entries" in t)
        setStore(
          "sel",
          t.id,
          t.entries.findIndex((e) => e.id === id),
        )
      else setStore("focus", id)
      clearSearch()
    })
    reveal()
  }

  function select(i: number) {
    setStore("sel", cur().id, i)
    reveal()
  }

  function reveal() {
    if (!scroll) return
    const i = shown().indexOf(setting())
    const target = scroll.getChildren()[i]
    if (!target) return
    const y = target.y - scroll.y
    if (y >= scroll.height) scroll.scrollBy(y - scroll.height + 1)
    if (y < 0) scroll.scrollBy(y)
  }

  function move(dir: number) {
    const s = sub()
    if (s && store.sub) {
      const n = values(s, ctx)?.length ?? 0
      if (n) setStore("sub", "idx", (store.sub.idx + dir + n) % n)
      return
    }
    if (store.query) {
      const n = hits().length
      if (n) setStore("hit", (store.hit + dir + n) % n)
      return
    }
    const n = rows().length
    if (n) select((idx() + dir + n) % n)
  }

  function switchTab(dir: number) {
    const n = tabs().length
    batch(() => {
      setStore("tab", (store.tab + dir + n) % n)
      setStore("focus", undefined)
    })
  }

  function side(dir: number) {
    const s = setting()
    if (s?.kind === "number") return void step(s, dir)
    switchTab(dir)
  }

  function groupJump(dir: number) {
    const list = groups()
    if (list.length < 2) return
    const next = list[(list.indexOf(setting()?.group ?? "") + dir + list.length) % list.length]
    select(rows().findIndex((s) => s.group === next))
  }

  function step(s: Setting, dir: number) {
    const cur = Number(value(s))
    const raw = Math.round((cur + dir * (s.step ?? 1)) * 1e6) / 1e6
    const next = Math.min(s.max ?? Infinity, Math.max(s.min ?? -Infinity, raw))
    if (next === cur) return
    void commit(s, next)
  }

  function activate() {
    const open = sub()
    if (open && store.sub) {
      const choice = values(open, ctx)?.[store.sub.idx]
      setStore("sub", undefined)
      refocus()
      if (!isDeepEqual(choice, value(open))) void commit(open, choice)
      return
    }
    if (store.query) {
      const hit = hits()[store.hit]
      if (hit) jump(hit.id)
      return
    }
    const s = setting()
    if (!s) return
    if (s.kind === "action") {
      s.run?.(ctx)
      return
    }
    if (s.screen) {
      setStore("screen", s.id)
      search?.blur()
      return
    }
    if (s.kind === "toggle" || s.kind === "choice") {
      const list = values(s, ctx) ?? []
      const i = list.findIndex((v) => isDeepEqual(v, value(s)))
      if (list.length > CYCLE_MAX) {
        setStore("sub", { id: s.id, idx: Math.max(0, i) })
        search?.blur()
        return
      }
      if (list.length) void commit(s, list[(i + 1) % list.length])
      return
    }
    if (s.kind === "number" || s.kind === "text") {
      const v = value(s)
      setStore("edit", { id: s.id, text: v === undefined || v === null ? "" : String(v) })
      search?.blur()
    }
  }

  function submitEdit() {
    const s = setting()
    const edit = store.edit
    if (!s || !edit) return
    const text = edit.text.trim()
    if (s.kind === "number" && text) {
      const n = Number(text)
      if (!Number.isFinite(n) || n < (s.min ?? -Infinity) || n > (s.max ?? Infinity)) {
        setStore(
          "errors",
          s.id,
          `Enter a number${s.min === undefined ? "" : ` from ${s.min}`}${s.max === undefined ? "" : ` to ${s.max}`}`,
        )
        return
      }
      endEdit()
      void commit(s, n)
      return
    }
    endEdit()
    void commit(s, text === "" ? null : text)
  }

  function endEdit() {
    setStore("edit", undefined)
    refocus()
  }

  function escape() {
    if (store.edit) return endEdit()
    if (store.sub) {
      setStore("sub", undefined)
      return refocus()
    }
    if (store.screen) {
      if (screenBack?.()) return
      screenBack = undefined
      setStore("screen", undefined)
      return refocus()
    }
    if (store.query) return clearSearch()
    if (tabBack?.()) return
    route.navigate(structuredClone(unwrap(params.back)))
  }

  function capture(on: boolean) {
    setStore("capture", on)
    if (on) search?.blur()
    else refocus()
  }

  Keymap.createLayer(() => ({
    mode: "settings",
    commands: [
      { bind: "up", title: "Previous setting", group: "Settings", enabled: listing, run: () => move(-1) },
      { bind: "down", title: "Next setting", group: "Settings", enabled: listing, run: () => move(1) },
      {
        bind: "left",
        title: "Previous tab",
        group: "Settings",
        enabled: () => !store.edit && !store.capture && !store.screen && !store.sub && !store.query,
        run: () => side(-1),
      },
      {
        bind: "right",
        title: "Next tab",
        group: "Settings",
        enabled: () => !store.edit && !store.capture && !store.screen && !store.sub && !store.query,
        run: () => side(1),
      },
      {
        bind: "tab",
        title: "Next section",
        group: "Settings",
        enabled: () => listing() && !store.query && !store.sub,
        run: () => groupJump(1),
      },
      {
        bind: "shift+tab",
        title: "Previous section",
        group: "Settings",
        enabled: () => listing() && !store.query && !store.sub,
        run: () => groupJump(-1),
      },
      { bind: "return", title: "Change setting", group: "Settings", enabled: listing, run: activate },
      {
        bind: "space",
        title: "Change setting",
        group: "Settings",
        enabled: () => listing() && !store.query,
        run: activate,
      },
      { bind: "escape", title: "Back", group: "Settings", run: escape },
    ],
  }))

  const hints = () => {
    if (store.screen) return ""
    if (store.edit) return "enter save · empty unsets · esc cancel"
    if (store.sub) return "enter choose · ↑↓ move · esc close"
    if (store.query) return "enter jump · ↑↓ move · esc clear search"
    const enter = setting()?.kind === "action" ? "enter open" : "enter edit"
    const tabs = setting()?.kind === "number" ? "←→ adjust" : "←→ tabs"
    return `${enter} · ↑↓ move · tab section · ${tabs} · type to search · esc back`
  }

  return (
    <box flexGrow={1} minHeight={0} backgroundColor={theme.background.base} flexDirection="column">
      <box flexShrink={0} border={["bottom"]} borderColor={theme.border.base}>
        <text fg={theme.text.muted}>settings</text>
      </box>
      <TabBar
        tabs={tabs()}
        current={store.tab}
        onSelect={(i) => {
          setStore("tab", i)
          setStore("focus", undefined)
        }}
      />
      <box flexDirection="row" flexShrink={0} border={["bottom"]} borderColor={theme.border.base}>
        <text flexShrink={0} fg={theme.text.formfield.selected}>
          {"› "}
        </text>
        <input
          flexGrow={1}
          placeholder="type to search"
          placeholderColor={theme.text.muted}
          textColor={theme.text.formfield.base}
          focusedTextColor={theme.text.formfield.focused}
          cursorColor={theme.text.formfield.focused}
          cursorStyle={config.data.cursor}
          onInput={(v) =>
            batch(() => {
              setStore("query", v)
              setStore("hit", 0)
            })
          }
          ref={(r: InputRenderable) => {
            search = r
            setTimeout(() => {
              if (!r.isDestroyed && !store.edit && !store.capture && !store.screen && !store.sub) r.focus()
            }, 1)
          }}
        />
      </box>
      <Show when={store.banner}>
        {(msg) => (
          <box flexShrink={0}>
            <text wrapMode="word" fg={theme.text.feedback.error.base}>
              {msg()}
            </text>
          </box>
        )}
      </Show>
      <box flexGrow={1} minHeight={0} flexDirection="row">
        <Show when={!store.query && groups().length >= 2 && !sub() && !screen()}>
          <Rail
            groups={groups()}
            current={setting()?.group}
            onSelect={(g) => select(rows().findIndex((s) => s.group === g))}
          />
        </Show>
        <box flexGrow={1} minWidth={0} flexDirection="column" paddingLeft={1}>
          <Show when={store.query}>
            <Show
              when={hits().length > 0}
              fallback={<text fg={theme.text.muted}>{`No settings match "${store.query.trim()}"`}</text>}
            >
              <scrollbox flexGrow={1} minHeight={0} scrollbarOptions={{ visible: false }}>
                <For each={grouped()}>
                  {(g) => (
                    <box flexShrink={0}>
                      <text fg={theme.text.muted}>{g.tab.title.toLowerCase()}</text>
                      <For each={g.hits}>
                        {(h) => {
                          const s = "kind" in h ? (h as Setting) : undefined
                          return (
                            <Row
                              label={h.label}
                              width={24}
                              value={s ? display(s, value(s)) : h.group}
                              active={hits()[store.hit] === h}
                              onMouseUp={() => jump(h.id)}
                            />
                          )
                        }}
                      </For>
                    </box>
                  )}
                </For>
              </scrollbox>
            </Show>
          </Show>
          <Show when={!store.query && sub()}>
            {(s) => (
              <box flexGrow={1} minHeight={0}>
                <text fg={theme.text.muted}>{s().label.toLowerCase()}</text>
                <scrollbox flexGrow={1} minHeight={0} scrollbarOptions={{ visible: false }}>
                  <For each={values(s(), ctx) ?? []}>
                    {(v, i) => (
                      <Row
                        label={display(s(), v)}
                        width={Math.max(8, display(s(), v).length)}
                        value={isDeepEqual(v, value(s())) ? "●" : ""}
                        active={i() === store.sub?.idx}
                      />
                    )}
                  </For>
                </scrollbox>
              </box>
            )}
          </Show>
          <Show when={!store.query && screen()} keyed>
            {(s) =>
              untrack(() =>
                s.screen?.({
                  setting: s,
                  ctx,
                  close: () => {
                    screenBack = undefined
                    setStore("screen", undefined)
                    refocus()
                    void refresh()
                  },
                  back: (fn) => (screenBack = fn),
                }),
              )
            }
          </Show>
          <Show when={!store.query && custom()} keyed>
            {(render) => <Custom render={render} focus={store.focus} capture={capture} back={(fn) => (tabBack = fn)} />}
          </Show>
          <Show when={!store.query && !sub() && !screen() && !custom()}>
            <scrollbox
              flexGrow={1}
              minHeight={0}
              scrollbarOptions={{ visible: false }}
              ref={(r: ScrollBoxRenderable) => (scroll = r)}
            >
              <For each={shown()}>
                {(s) => {
                  const o = () => (s.source === "server" ? overridden(s) : undefined)
                  return (
                    <Row
                      label={s.label}
                      width={width()}
                      value={display(s, value(s))}
                      active={s === setting()}
                      changed={!isDeepEqual(value(s), s.default)}
                      pending={!!store.pending[s.id]}
                      error={store.errors[s.id]}
                      badge={o() ? badge(s, o()!.value) : undefined}
                      onMouseUp={() => select(rows().indexOf(s))}
                      edit={
                        store.edit?.id === s.id ? (
                          <input
                            flexGrow={1}
                            value={store.edit.text}
                            textColor={theme.text.formfield.base}
                            focusedTextColor={theme.text.formfield.focused}
                            focusedBackgroundColor={theme.background.formfield.focused}
                            cursorColor={theme.text.formfield.focused}
                            cursorStyle={config.data.cursor}
                            onInput={(v) => setStore("edit", "text", v)}
                            onSubmit={submitEdit}
                            ref={(r: InputRenderable) => setTimeout(() => !r.isDestroyed && r.focus(), 1)}
                          />
                        ) : undefined
                      }
                    />
                  )
                }}
              </For>
            </scrollbox>
          </Show>
          <Show when={focused()}>
            {(s) => (
              <box flexShrink={0} paddingTop={1}>
                <text fg={theme.text.muted} wrapMode="word">
                  {s().description + envNote(s())}
                </text>
              </box>
            )}
          </Show>
        </box>
      </box>
      <box flexShrink={0} border={["top"]} borderColor={theme.border.base}>
        <text fg={theme.text.muted} wrapMode="none">
          {hints()}
        </text>
      </box>
    </box>
  )
}

function Custom(props: TabProps & { render: Component<TabProps> }) {
  onCleanup(() => {
    props.capture(false)
    props.back(undefined)
  })
  return untrack(() =>
    props.render({
      get focus() {
        return props.focus
      },
      capture: props.capture,
      back: props.back,
    }),
  )
}

function envNote(entry: SearchEntry) {
  if (!("env" in entry) || typeof entry.env !== "string" || process.env[entry.env] === undefined) return ""
  return ` Overridden by $${entry.env}.`
}
