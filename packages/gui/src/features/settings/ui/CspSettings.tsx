import type { CspProvider } from "@supercode/client"
import { useEffect, useState } from "react"
import {
  createSupercodeTransport,
  SUPERCODE_CONNECTION_CHANGE_EVENT,
  type SupercodeTransport,
} from "../../../integrations/harness/providers/supercode/supercodeTransport"
import { SecondaryButton } from "../../../shared/ui/SecondaryButton"
import { Group, Row, Toggle } from "./SettingsParts"

type Transport = Pick<SupercodeTransport, "connect" | "csp" | "updateSettings">
type Change = { enabled?: boolean; required?: boolean; max_tokens?: number; max_items?: number; timeout_ms?: number }

const input =
  "w-20 rounded-md border border-content/15 bg-background-base px-2 py-1 text-right text-[12px] text-content focus-visible:outline-2 focus-visible:outline-accent disabled:opacity-50"

const words = (text: string) =>
  (text.match(/"[^"]*"|'[^']*'|\S+/g) ?? []).map((word) => word.replace(/^(["'])(.*)\1$/, "$2"))

function state(provider: CspProvider) {
  if (!provider.enabled) return { text: "Disabled", dot: "bg-content/30" }
  if (provider.state === "failed") return { text: "Failed", dot: "bg-danger" }
  if (provider.state === "connected") return { text: "Connected", dot: "bg-accent" }
  return { text: "Not started yet", dot: "bg-content/30" }
}

function Budget({
  label,
  value,
  disabled,
  onCommit,
}: {
  label: string
  value: number
  disabled: boolean
  onCommit: (value: number) => void
}) {
  return (
    <label className="flex items-center gap-1.5 text-[12px] text-content/55">
      {label}
      <input
        type="number"
        min={1}
        step={1}
        key={value}
        defaultValue={value}
        disabled={disabled}
        aria-label={label}
        className={input}
        onBlur={(event) => {
          const next = event.currentTarget.valueAsNumber
          if (Number.isInteger(next) && next > 0 && next !== value) onCommit(next)
          else event.currentTarget.value = String(value)
        }}
      />
    </label>
  )
}

export function CspSettings({ directory, transport }: { directory?: string; transport?: Transport }) {
  const [client] = useState<Transport>(() => transport ?? createSupercodeTransport())
  const [connectionRevision, setConnectionRevision] = useState(0)
  const [providers, setProviders] = useState<CspProvider[]>()
  const [status, setStatus] = useState<"loading" | "ready" | "saving" | "error">("loading")
  const [error, setError] = useState("")
  const [refresh, setRefresh] = useState(0)
  const [removing, setRemoving] = useState<string>()
  const [id, setId] = useState("")
  const [command, setCommand] = useState("")

  useEffect(() => {
    const onConnection = () => setConnectionRevision((value) => value + 1)
    window.addEventListener(SUPERCODE_CONNECTION_CHANGE_EVENT, onConnection)
    return () => window.removeEventListener(SUPERCODE_CONNECTION_CHANGE_EVENT, onConnection)
  }, [])

  useEffect(() => {
    let active = true
    setStatus("loading")
    setError("")
    void (async () => {
      if ((await client.connect()) !== "connected") throw new Error("Supercode server is unavailable")
      return client.csp(directory)
    })()
      .then((list) => {
        if (!active) return
        setProviders(list)
        setStatus("ready")
      })
      .catch((cause: unknown) => {
        if (!active) return
        setProviders(undefined)
        setError(cause instanceof Error ? cause.message : "Could not load context providers")
        setStatus("error")
      })
    return () => {
      active = false
    }
  }, [directory, refresh, connectionRevision, client])

  const write = async (providerID: string, change: (Change & { command?: string[] }) | null) => {
    setStatus("saving")
    setError("")
    try {
      await client.updateSettings({ csp: { providers: { [providerID]: change } } })
      setProviders(await client.csp(directory))
      setStatus("ready")
      return true
    } catch (cause) {
      setError(cause instanceof Error ? cause.message : "Could not save context providers")
      setStatus("error")
      return false
    }
  }

  const busy = status === "saving"
  const draft = words(command)
  const valid = /^[a-zA-Z][a-zA-Z0-9_.-]*$/.test(id) && draft.length > 0 && !providers?.some((item) => item.id === id)

  return (
    <>
      <Group
        id="csp-providers"
        title="Context providers"
        description="Context Server Protocol (CSP) providers are local processes that return scoped context before each model request. Token counts are estimated."
        action={<SecondaryButton onClick={() => setRefresh((value) => value + 1)}>Refresh</SecondaryButton>}
      >
        {status === "loading" ? <Row label="Loading context providers…" /> : null}
        {error ? (
          <Row
            label={
              <span role="alert" className="text-danger">
                {error}
              </span>
            }
          />
        ) : null}
        {providers?.length === 0 ? (
          <Row
            label="No context providers"
            description="A provider returns notes, docs or any project context the model should see. Add one below or run: supercode csp add <id> -- <command>"
          />
        ) : null}
        {providers?.map((provider) => {
          const view = state(provider)
          return (
            <Row
              key={provider.id}
              label={
                <span className="flex items-center gap-2">
                  {provider.id}
                  <span className="flex items-center gap-1.5 text-[12px] font-normal text-content/55">
                    <span aria-hidden className={`size-1.5 rounded-full ${view.dot}`} />
                    {view.text}
                    {provider.items === undefined ? "" : ` · ${provider.items} items last step`}
                  </span>
                </span>
              }
              description={[
                provider.command.join(" "),
                provider.env_keys.length ? `env: ${provider.env_keys.join(", ")}` : "",
                provider.error ? `Last error: ${provider.error}` : "",
              ]
                .filter(Boolean)
                .join(" · ")}
            >
              <Toggle
                label={`Enable ${provider.id}`}
                on={provider.enabled}
                disabled={busy}
                onChange={(enabled) => void write(provider.id, { enabled })}
              />
              <label className="flex items-center gap-1.5 text-[12px] text-content/55">
                Required
                <Toggle
                  label={`Require ${provider.id}`}
                  on={provider.required}
                  disabled={busy}
                  onChange={(required) => void write(provider.id, { required })}
                />
              </label>
              <Budget
                label="Max tokens (estimated)"
                value={provider.max_tokens}
                disabled={busy}
                onCommit={(max_tokens) => void write(provider.id, { max_tokens })}
              />
              <Budget
                label="Max items"
                value={provider.max_items}
                disabled={busy}
                onCommit={(max_items) => void write(provider.id, { max_items })}
              />
              <Budget
                label="Timeout (ms)"
                value={provider.timeout_ms}
                disabled={busy}
                onCommit={(timeout_ms) => void write(provider.id, { timeout_ms })}
              />
              {removing === provider.id ? (
                <>
                  <SecondaryButton
                    disabled={busy}
                    onClick={() => void write(provider.id, null).then(() => setRemoving(undefined))}
                  >
                    Confirm remove
                  </SecondaryButton>
                  <SecondaryButton onClick={() => setRemoving(undefined)}>Cancel</SecondaryButton>
                </>
              ) : (
                <SecondaryButton disabled={busy} onClick={() => setRemoving(provider.id)}>
                  Remove
                </SecondaryButton>
              )}
            </Row>
          )
        })}
      </Group>
      <Group
        title="Add provider"
        description="Saved to your global config. Environment values are set in supercode.json."
      >
        <Row label="Provider" description="An id, then the command that starts it over stdio.">
          <input
            aria-label="Provider id"
            placeholder="notes"
            value={id}
            onChange={(event) => setId(event.target.value)}
            className={`${input} w-28 text-left`}
          />
          <input
            aria-label="Provider command"
            placeholder="bun ./provider.ts"
            value={command}
            onChange={(event) => setCommand(event.target.value)}
            className={`${input} w-56 text-left`}
          />
          <SecondaryButton
            disabled={!valid || busy || status === "error"}
            onClick={() =>
              void write(id, { command: draft }).then((ok) => {
                if (!ok) return
                setId("")
                setCommand("")
              })
            }
          >
            Add
          </SecondaryButton>
        </Row>
      </Group>
    </>
  )
}
