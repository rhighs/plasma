import type { ConfigUpdateInput, IntegrationInfo } from "@supercode/client"
import { createEffect, createSignal, For, on, onMount, Show } from "solid-js"
import { createStore } from "solid-js/store"
import { useClient } from "../../../context/client"
import { useData } from "../../../context/data"
import { Keymap } from "../../../context/keymap"
import { useTheme } from "../../../context/theme"
import { useDialog } from "../../../ui/dialog"
import { useToast } from "../../../ui/toast"
import { DialogIntegration, connectionSummary } from "../../dialog-integration"
import type { SearchEntry, TabProps } from "../registry"
import { Row } from "../rows"
import { disabled, isRef, rec, schema, toggle, type Json } from "./schemas"
import { Wizard, type Saved } from "./wizard"

export const search: readonly SearchEntry[] = [
  {
    id: "providers.add",
    tab: "providers",
    group: "Custom",
    label: "Add custom provider",
    description:
      "Declare an OpenAI or Anthropic compatible server such as vLLM, llama.cpp, LM Studio, Ollama or LiteLLM.",
    keywords: ["custom", "provider", "base url", "vllm", "ollama", "llama.cpp", "lm studio", "litellm"],
  },
  {
    id: "providers.connect",
    tab: "providers",
    group: "Connected",
    label: "Connect an integration",
    description: "Sign in to a catalog provider such as OpenAI, Anthropic or GitHub Copilot.",
    keywords: ["login", "api key", "oauth", "integration", "credential"],
  },
]

const [failed, setFailed] = createStore<Record<string, boolean | undefined>>({})

type Item =
  | { type: "custom"; id: string; raw: Json }
  | { type: "add" }
  | { type: "integration"; info: IntegrationInfo }
  | { type: "connect" }

export function ProvidersTab(props: TabProps) {
  const client = useClient()
  const data = useData()
  const dialog = useDialog()
  const theme = useTheme()
  const toast = useToast()
  const [global, setGlobal] = createSignal<Json>({})
  const [st, setSt] = createStore({
    sel: 0,
    wizard: undefined as { id?: string } | undefined,
    confirm: undefined as string | undefined,
  })
  let wizardBack: (() => boolean) | undefined

  onMount(() => {
    props.back(() => (st.wizard ? (wizardBack?.() ?? false) : false))
    data.location.integration.invalidate()
    void refresh()
  })

  function refresh() {
    data.location.integration.invalidate()
    data.location.provider.invalidate()
    data.location.model.invalidate()
    return Promise.all([
      client.api.config.global().then(setGlobal),
      data.location.integration.sync(),
      data.location.provider.sync(),
      data.location.model.sync(),
    ]).catch(toast.error)
  }

  const integrations = () => data.location.integration.list() ?? []
  const providers = () => rec(global().providers) ?? {}
  const custom = () =>
    Object.entries(providers()).flatMap(([id, val]) => {
      const raw = rec(val)
      return raw && typeof raw.package === "string" ? [{ type: "custom" as const, id, raw }] : []
    })
  const items = (): Item[] => {
    const ids = new Set(custom().map((c) => c.id))
    return [
      ...custom(),
      { type: "add" },
      ...integrations()
        .filter((info) => info.connections.length > 0 && info.metadata?.source !== "mcp" && !ids.has(info.id))
        .map((info) => ({ type: "integration" as const, info })),
      { type: "connect" },
    ]
  }
  const idx = () => Math.min(st.sel, items().length - 1)
  const cur = () => items()[idx()]
  const width = () => Math.min(28, Math.max(26, ...custom().map((c) => label(c.raw, c.id).length)))

  createEffect(
    on(
      () => props.focus,
      (focus) => {
        const type = focus === "providers.add" ? "add" : focus === "providers.connect" ? "connect" : undefined
        if (type)
          setSt(
            "sel",
            items().findIndex((i) => i.type === type),
          )
      },
    ),
  )

  function taken(id: string) {
    if (id in providers() || integrations().some((i) => i.id === id)) return true
    return (data.location.config.list() ?? []).some(
      (e) => e.type === "document" && !!rec(rec(e.info as Json)?.providers)?.[id],
    )
  }

  function status(id: string, raw: Json) {
    if (failed[id]) return { warning: "last test failed" }
    if (disabled(raw)) return { badge: "disabled" }
    const info = integrations().find((i) => i.id === id)
    if (info?.connections.length || isRef(rec(raw.settings)?.apiKey)) return {}
    return { warning: "key not saved" }
  }

  function move(dir: number) {
    const n = items().length
    setSt({ sel: (idx() + dir + n) % n, confirm: undefined })
  }

  function open() {
    const item = cur()
    setSt("confirm", undefined)
    if (item?.type === "custom") return start(item.id)
    if (item?.type === "add") return start()
    if (item?.type === "integration")
      return dialog.replace(() => <DialogIntegration integrationID={item.info.id} autoConnect />)
    if (item?.type === "connect") dialog.replace(() => <DialogIntegration />)
  }

  function start(id?: string) {
    setSt("wizard", { id })
    props.capture(true)
  }

  function close() {
    wizardBack = undefined
    setSt("wizard", undefined)
    props.capture(false)
  }

  function saved(res: Saved) {
    setFailed(res.id, res.failed || undefined)
    close()
    if (res.keyErr) toast.show({ variant: "error", message: `Key not saved: ${res.keyErr}` })
    void refresh()
  }

  async function disable() {
    const item = cur()
    if (item?.type !== "custom") return
    await client.api.config
      .update({ providers: { [item.id]: toggle(item.raw) } } as ConfigUpdateInput)
      .then(refresh)
      .catch(toast.error)
  }

  async function remove() {
    const item = cur()
    if (item?.type !== "custom") return
    if (st.confirm !== item.id) return setSt("confirm", item.id)
    setSt("confirm", undefined)
    await client.api.integration
      .list()
      .then(async (res) => {
        const creds = res.data.find((i) => i.id === item.id)?.connections.filter((c) => c.type === "credential") ?? []
        await client.api.config.update({ providers: { [item.id]: null } })
        await Promise.all(creds.map((c) => client.api.credential.remove({ credentialID: c.id })))
        setFailed(item.id, undefined)
      })
      .then(refresh)
      .catch(toast.error)
  }

  Keymap.createLayer(() => ({
    mode: "settings",
    priority: 1,
    enabled: () => !st.wizard,
    commands: [
      { bind: "up", title: "Previous provider", group: "Providers", run: () => move(-1) },
      { bind: "down", title: "Next provider", group: "Providers", run: () => move(1) },
      { bind: "return", title: "Open provider", group: "Providers", run: open },
      {
        bind: "ctrl+t",
        title: "Disable or enable provider",
        group: "Providers",
        enabled: () => cur()?.type === "custom",
        run: () => void disable(),
      },
      {
        bind: "ctrl+d",
        title: "Remove provider",
        group: "Providers",
        enabled: () => cur()?.type === "custom",
        run: () => void remove(),
      },
    ],
  }))

  const Heading = (p: { title: string }) => <text fg={theme.text.muted}>{p.title.toLowerCase()}</text>

  return (
    <Show
      when={st.wizard}
      keyed
      fallback={
        <box flexGrow={1} minHeight={0} flexDirection="column">
          <scrollbox flexGrow={1} minHeight={0} scrollbarOptions={{ visible: false }}>
            <For each={items()}>
              {(item, i) => {
                const active = () => i() === idx()
                if (item.type === "custom") {
                  const models = () => Object.keys(rec(item.raw.models) ?? {}).length
                  const url = () => rec(item.raw.settings)?.baseURL
                  return (
                    <box flexShrink={0}>
                      <Show when={i() === 0}>
                        <Heading title="Custom" />
                      </Show>
                      <Row
                        label={label(item.raw, item.id)}
                        width={width()}
                        active={active()}
                        value={
                          st.confirm === item.id
                            ? `Press ctrl+d again to remove ${item.id}`
                            : [
                                typeof url() === "string" ? url() : "no URL",
                                schema(item.raw.package)?.short ?? String(item.raw.package),
                                `${models()} ${models() === 1 ? "model" : "models"}`,
                              ].join(" · ")
                        }
                        badge={status(item.id, item.raw).badge}
                        warning={status(item.id, item.raw).warning}
                        onMouseUp={() => setSt("sel", i())}
                      />
                    </box>
                  )
                }
                if (item.type === "add")
                  return (
                    <box flexShrink={0}>
                      <Show when={i() === 0}>
                        <Heading title="Custom" />
                      </Show>
                      <Row label="+ Add custom provider…" width={width()} value="" active={active()} />
                    </box>
                  )
                if (item.type === "integration")
                  return (
                    <box flexShrink={0}>
                      <Show when={items()[i() - 1]?.type === "add"}>
                        <box paddingTop={1}>
                          <Heading title="Connected" />
                        </box>
                      </Show>
                      <Row
                        label={item.info.name}
                        width={width()}
                        value={connectionSummary(item.info)}
                        active={active()}
                      />
                    </box>
                  )
                return (
                  <box flexShrink={0}>
                    <Show when={items()[i() - 1]?.type === "add"}>
                      <box paddingTop={1}>
                        <Heading title="Connected" />
                      </box>
                    </Show>
                    <Row label="+ Connect an integration…" width={width()} value="" active={active()} />
                  </box>
                )
              }}
            </For>
          </scrollbox>
          <text fg={theme.text.muted} wrapMode="none">
            {cur()?.type === "custom" ? "enter edit · ctrl+t disable/enable · ctrl+d remove" : "enter open"}
          </text>
        </box>
      }
    >
      {(w) => (
        <Wizard
          id={w.id}
          raw={w.id ? rec(providers()[w.id]) : undefined}
          taken={taken}
          register={(fn) => (wizardBack = fn)}
          close={close}
          saved={saved}
        />
      )}
    </Show>
  )
}

function label(raw: Json, id: string) {
  return typeof raw.name === "string" ? raw.name : id
}
