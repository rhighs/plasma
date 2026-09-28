import { InputRenderable, TextAttributes } from "@opentui/core"
import type { ConfigUpdateInput } from "@supercode/client"
import { For, Match, Show, Switch, onMount } from "solid-js"
import { createStore, produce } from "solid-js/store"
import { useConfig } from "../../../config"
import { useClient } from "../../../context/client"
import { Keymap } from "../../../context/keymap"
import { useTheme } from "../../../context/theme"
import { errorMessage } from "../../../util/error"
import { Row } from "../rows"
import { SCHEMAS, build, isRef, origin, prefill, rec, slug, type Draft, type Json, type Model } from "./schemas"

type Step = "schema" | "url" | "key" | "test" | "models" | "name"
type Field = { kind: "id" | "context" | "output"; idx: number; auto: boolean }
type Probe = { state: "idle" | "running" | "ok" | "failed"; error?: string; ms?: number; count?: number }

const STEPS: readonly Step[] = ["schema", "url", "key", "test", "models", "name"]
const TITLES: Record<Step, string> = {
  schema: "API schema",
  url: "Base URL",
  key: "API key",
  test: "Connection test",
  models: "Models",
  name: "Name",
}

export type Saved = { id: string; failed: boolean; keyErr?: string }

export function Wizard(props: {
  id?: string
  raw?: Json
  taken: (id: string) => boolean
  register: (fn: () => boolean) => void
  close: () => void
  saved: (res: Saved) => void
}) {
  const client = useClient()
  const theme = useTheme()
  const config = useConfig()
  const initial = props.id && props.raw ? prefill(props.id, props.raw) : undefined
  const host = initial && origin(initial.url)
  const [w, setW] = createStore({
    step: "schema" as Step,
    sel: Math.max(0, SCHEMAS.findIndex((s) => s.pkg === initial?.pkg)),
    text: "",
    err: undefined as string | undefined,
    probe: { state: "idle" } as Probe,
    field: undefined as Field | undefined,
    saving: false,
    draft: (initial ?? { pkg: SCHEMAS[0].pkg, url: "", key: { type: "keep" }, models: [], name: "" }) as Draft,
  })
  let run = 0

  onMount(() => props.register(esc))

  const rows = () => w.draft.models.length + 2

  function go(step: Step) {
    setW({
      step,
      err: undefined,
      field: undefined,
      sel: step === "schema" ? SCHEMAS.findIndex((s) => s.pkg === w.draft.pkg) : 0,
      text: step === "url" ? w.draft.url : step === "name" ? w.draft.name : "",
    })
  }

  function esc() {
    if (w.saving) return true
    if (w.field) {
      setW({ field: undefined, err: undefined })
      return true
    }
    const idx = STEPS.indexOf(w.step)
    if (idx === 0) {
      props.close()
      return true
    }
    run++
    if (w.probe.state === "running") setW("probe", { state: "idle" })
    go(STEPS[idx - 1])
    return true
  }

  function move(dir: number) {
    const n = w.step === "schema" ? SCHEMAS.length : rows()
    setW("sel", (w.sel + dir + n) % n)
  }

  function submit() {
    const text = w.text.trim()
    if (w.field) return submitField(w.field, text)
    if (w.step === "url") {
      if (!origin(text)) return setW("err", "Enter an http or https URL")
      setW("draft", "url", text)
      return go("key")
    }
    if (w.step === "key") {
      if (text) return test({ type: "set", key: text })
      if (host && host !== origin(w.draft.url))
        return setW("err", "The URL host changed: enter a new key, or press ctrl+d to clear the stored key")
      return test({ type: "keep" })
    }
    if (w.step === "name") return name(text)
  }

  function activate() {
    if (w.step === "schema") {
      setW("draft", "pkg", SCHEMAS[w.sel].pkg)
      return go("url")
    }
    if (w.step === "test") {
      if (w.probe.state === "ok" || w.probe.state === "failed") go("models")
      return
    }
    if (w.step !== "models") return
    const n = w.draft.models.length
    if (w.sel < n) return setW({ field: { kind: "context", idx: w.sel, auto: false }, text: str(w.draft.models[w.sel].context) })
    if (w.sel === n) return setW({ field: { kind: "id", idx: -1, auto: false }, text: "" })
    proceed()
  }

  function toggle() {
    if (w.step !== "models" || w.sel >= w.draft.models.length) return
    setW("draft", "models", w.sel, "on", (on) => !on)
  }

  function proceed() {
    const idx = w.draft.models.findIndex((m) => m.on && m.context === undefined)
    if (idx >= 0) return setW({ field: { kind: "context", idx, auto: true }, text: "", err: undefined })
    if (!w.draft.models.some((m) => m.on)) return setW("err", "Pick at least one model")
    go("name")
  }

  function submitField(field: Field, text: string) {
    if (field.kind === "id") {
      if (!text) return setW("err", "Enter a model id")
      if (w.draft.models.some((m) => m.id === text)) return setW("err", `"${text}" is already listed`)
      const idx = w.draft.models.length
      setW(
        produce((s) => {
          s.draft.models.push({ id: text, on: true, probed: false })
          s.field = { kind: "context", idx, auto: false }
          s.text = ""
          s.err = undefined
        }),
      )
      return
    }
    const val = text ? Number(text) : undefined
    if (val !== undefined && (!Number.isInteger(val) || val <= 0)) return setW("err", "Enter a whole number of tokens")
    if (field.kind === "context" && val === undefined && field.auto) return setW("err", "Enter a context limit")
    if (field.kind === "context") {
      setW(
        produce((s) => {
          s.draft.models[field.idx].context = val
          s.field = { ...field, kind: "output" }
          s.text = str(s.draft.models[field.idx].output)
          s.err = undefined
        }),
      )
      return
    }
    setW(
      produce((s) => {
        s.draft.models[field.idx].output = val
        s.field = undefined
        s.err = undefined
      }),
    )
    if (field.auto) proceed()
  }

  function test(key: Draft["key"]) {
    setW(
      produce((s) => {
        s.draft.key = key
        s.step = "test"
        s.err = undefined
        s.probe = { state: "running" }
      }),
    )
    const id = ++run
    const headers = Object.fromEntries(
      Object.entries(rec(props.raw?.headers) ?? {}).filter(
        (e): e is [string, string] => typeof e[1] === "string" && !isRef(e[1]),
      ),
    )
    client.api.provider
      .probe({
        package: w.draft.pkg,
        baseURL: w.draft.url,
        ...(key.type === "set" ? { key: key.key } : {}),
        ...(Object.keys(headers).length ? { headers } : {}),
      })
      .then((res) => {
        if (id !== run) return
        if (!res.ok) {
          setW("probe", { state: "failed", error: res.error ?? `HTTP ${res.status ?? "error"}` })
          return
        }
        const models = merge(
          w.draft.models,
          res.models.map((m) => ({ id: m.id, context: typeof m.context === "number" ? m.context : undefined })),
          !props.id,
        )
        setW(
          produce((s) => {
            s.probe = { state: "ok", ms: Number(res.ms), count: res.models.length }
            s.draft.models = models
          }),
        )
        go("models")
      })
      .catch((err: unknown) => {
        if (id !== run) return
        setW("probe", { state: "failed", error: errorMessage(err) })
      })
  }

  function name(text: string) {
    const label = text || w.draft.name
    if (!label) return setW("err", "Enter a name")
    const id = props.id ?? slug(label)
    if (!id) return setW("err", "Use letters or digits in the name")
    if (!props.id && props.taken(id)) return setW("err", `"${id}" is already used by another provider`)
    setW("draft", "name", label)
    void save(id)
  }

  async function save(id: string) {
    setW({ saving: true, err: undefined })
    const { entry, literal } = build(props.raw, w.draft)
    const ok = await client.api.config
      .update({ providers: { [id]: entry } } as ConfigUpdateInput)
      .then(() => true)
      .catch((err: unknown) => {
        setW({ saving: false, err: errorMessage(err) })
        return false
      })
    if (!ok) return
    const key = w.draft.key
    const secret = key.type === "set" ? key.key : key.type === "keep" ? literal : undefined
    const keyErr = await credentials(id, secret, key.type === "clear").then(
      () => undefined,
      (err: unknown) => errorMessage(err),
    )
    props.saved({ id, failed: w.probe.state === "failed", keyErr })
  }

  async function credentials(id: string, secret: string | undefined, clear: boolean) {
    if (clear) {
      const res = await client.api.integration.list()
      const creds = res.data.find((i) => i.id === id)?.connections.filter((c) => c.type === "credential") ?? []
      await Promise.all(creds.map((c) => client.api.credential.remove({ credentialID: c.id })))
    }
    if (!secret) return
    await until(id)
    await client.api.integration.connect.key({ integrationID: id, key: secret })
  }

  async function until(id: string) {
    for (let i = 0; i < 50; i++) {
      const res = await client.api.integration.list()
      if (res.data.some((x) => x.id === id)) return
      await new Promise((r) => setTimeout(r, 100))
    }
    throw new Error(`Provider "${id}" did not load`)
  }

  const listing = () => !w.saving && (w.step === "schema" || (w.step === "models" && !w.field))

  Keymap.createLayer(() => ({
    mode: "settings",
    priority: 1,
    commands: [
      { bind: "up", title: "Previous", group: "Provider", enabled: listing, run: () => move(-1) },
      { bind: "down", title: "Next", group: "Provider", enabled: listing, run: () => move(1) },
      {
        bind: "return",
        title: "Continue",
        group: "Provider",
        enabled: () => listing() || (w.step === "test" && w.probe.state !== "running"),
        run: activate,
      },
      {
        bind: "space",
        title: "Include model",
        group: "Provider",
        enabled: () => listing() && w.step === "models",
        run: toggle,
      },
      {
        bind: "ctrl+d",
        title: "Clear stored key",
        group: "Provider",
        enabled: () => !!props.id && w.step === "key" && !w.saving,
        run: () => test({ type: "clear" }),
      },
    ],
  }))

  const hint = () => {
    if (w.saving) return "saving…"
    if (w.field) return "enter confirm · esc cancel"
    if (w.step === "schema") return "enter choose · ↑↓ move · esc cancel"
    if (w.step === "models") return "space include · enter set limits · ↑↓ move · esc back"
    if (w.step === "test") {
      if (w.probe.state === "failed") return "enter save anyway · esc back"
      if (w.probe.state === "ok") return "enter continue · esc back"
      return "esc back"
    }
    if (w.step === "key" && props.id) return "enter keep · ctrl+d clear stored key · esc back"
    return "enter continue · esc back"
  }

  const placeholder = () => {
    if (w.field?.kind === "id") return "model id"
    if (w.field) return "tokens"
    if (w.step === "url") return "http://localhost:8000/v1"
    if (w.step === "key") return props.id ? "enter to keep the stored key" : "optional, enter to skip"
    return props.id ? w.draft.name : "My server"
  }

  const prompt = () => {
    const f = w.field
    if (!f) return TITLES[w.step]
    if (f.kind === "id") return "Model id"
    const id = w.draft.models[f.idx]?.id
    return f.kind === "context" ? `Context limit for ${id}` : `Output limit for ${id} (optional)`
  }

  const input = () => {
    if (w.field) return `${w.field.kind}:${w.field.idx}`
    if (w.step === "url" || w.step === "key" || w.step === "name") return w.step
    return undefined
  }

  return (
    <box flexGrow={1} minHeight={0} flexDirection="column">
      <text fg={theme.text.base} attributes={TextAttributes.BOLD}>
        {props.id ? `Edit ${props.id}` : "Add custom provider"}
      </text>
      <text fg={theme.text.muted}>{`Step ${STEPS.indexOf(w.step) + 1}/${STEPS.length} · ${TITLES[w.step]}`}</text>
      <box flexShrink={0} paddingTop={1} flexDirection="column">
        <Switch>
          <Match when={input()}>
            {(key) => (
              <box flexDirection="column">
                <text fg={theme.text.base}>{prompt()}</text>
                <Show when={key()} keyed>
                  <box flexDirection="row">
                    <text fg={theme.text.muted}>{"› "}</text>
                    <input
                      flexGrow={1}
                      value={w.text}
                      placeholder={placeholder()}
                      placeholderColor={theme.text.muted}
                      textColor={theme.text.formfield.base}
                      focusedTextColor={theme.text.formfield.focused}
                      cursorColor={theme.text.formfield.focused}
                      cursorStyle={config.data.cursor}
                      onInput={(v) => setW("text", v)}
                      onSubmit={submit}
                      ref={(r: InputRenderable) => setTimeout(() => !r.isDestroyed && r.focus(), 1)}
                    />
                  </box>
                </Show>
                <Show when={w.step === "name" && !props.id && slug(w.text)}>
                  {(id) => <text fg={theme.text.muted}>{`id: ${id()}`}</text>}
                </Show>
              </box>
            )}
          </Match>
          <Match when={w.step === "schema"}>
            <For each={SCHEMAS}>
              {(s, i) => <Row label={s.label} width={24} value={s.hint} active={i() === w.sel} />}
            </For>
          </Match>
          <Match when={w.step === "test"}>
            <Switch>
              <Match when={w.probe.state === "running"}>
                <text fg={theme.text.muted}>{`Testing ${w.draft.url}…`}</text>
              </Match>
              <Match when={w.probe.state === "ok"}>
                <text fg={theme.text.feedback.success.base}>
                  {`Connected in ${w.probe.ms} ms · ${w.probe.count} models reported`}
                </text>
              </Match>
              <Match when={w.probe.state === "failed"}>
                <text fg={theme.text.feedback.error.base} wrapMode="word">
                  {`Connection failed: ${w.probe.error}`}
                </text>
                <text fg={theme.text.muted}>You can save anyway and add model ids by hand.</text>
              </Match>
            </Switch>
          </Match>
          <Match when={w.step === "models"}>
            <Show when={w.draft.models.length === 0}>
              <text fg={theme.text.muted}>The server reported no models; type the ids you want to use.</text>
            </Show>
            <For each={w.draft.models}>
              {(m, i) => (
                <Row label={`[${m.on ? "x" : " "}] ${m.id}`} width={28} value={limits(m)} active={i() === w.sel} />
              )}
            </For>
            <Row label="+ Type a model id…" width={28} value="" active={w.sel === w.draft.models.length} />
            <Row label="Continue" width={28} value="" active={w.sel === w.draft.models.length + 1} />
          </Match>
        </Switch>
      </box>
      <Show when={w.err}>
        {(msg) => (
          <text fg={theme.text.feedback.error.base} wrapMode="word">
            {msg()}
          </text>
        )}
      </Show>
      <box flexGrow={1} />
      <text fg={theme.text.muted} wrapMode="none">
        {hint()}
      </text>
    </box>
  )
}

function merge(cur: readonly Model[], probed: readonly { id: string; context?: number }[], on: boolean): Model[] {
  const next = cur.map((m) => {
    const hit = probed.find((p) => p.id === m.id)
    return hit ? { ...m, probed: true, context: m.context ?? hit.context } : m
  })
  const added = probed
    .filter((p) => !cur.some((m) => m.id === p.id))
    .map((p): Model => ({ id: p.id, context: p.context, on, probed: true }))
  return [...next, ...added]
}

function limits(m: Model) {
  return `context ${m.context ?? "—"} · output ${m.output ?? "—"}`
}

function str(val: number | undefined) {
  return val === undefined ? "" : String(val)
}
