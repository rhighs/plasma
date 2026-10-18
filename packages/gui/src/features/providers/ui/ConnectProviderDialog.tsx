import type { FormAnswer, IntegrationInfo, IntegrationOauthConnectOutput } from "@supercode/client"
import { openUrl } from "@tauri-apps/plugin-opener"
import { useCallback, useEffect, useRef, useState } from "react"
import { Modal } from "../../../shared/ui/Modal"
import {
  connectProviderClient,
  providerFormAnswer,
  refreshProviderModels,
  type ConnectMethod,
  type ProviderClient,
} from "../model/supercodeProviders"
import { CustomProviderForm } from "./CustomProviderForm"
import { ProviderFields, PROVIDER_BUTTON, PROVIDER_INPUT } from "./ProviderFields"

type Props = {
  directory?: string
  client?: ProviderClient
  onClose: () => void
  onConnected: () => void
}

export function ConnectProviderDialog({ directory, client, onClose, onConnected }: Props) {
  const mounted = useRef(true)
  const [api, setApi] = useState(client)
  const [integrations, setIntegrations] = useState<IntegrationInfo[]>([])
  const [query, setQuery] = useState("")
  const [selected, setSelected] = useState<IntegrationInfo>()
  const [method, setMethod] = useState<ConnectMethod>()
  const [custom, setCustom] = useState(false)
  const [error, setError] = useState("")
  const [loading, setLoading] = useState(true)
  const [retry, setRetry] = useState(0)
  const [connected, setConnected] = useState("")

  useEffect(() => {
    mounted.current = true
    let cancelled = false
    setLoading(true)
    setError("")
    void (async () => {
      const next = client ?? (await connectProviderClient())
      const result = await next.integration.list({ location: directory ? { directory } : undefined })
      if (cancelled) return
      setApi(next)
      setIntegrations(
        result.data
          .filter((entry) => entry.metadata?.source !== "mcp" && !["opencode", "opencode-go"].includes(entry.id))
          .sort((a, b) => a.name.localeCompare(b.name)),
      )
    })()
      .catch((reason: unknown) => {
        if (!cancelled)
          setError(
            reason instanceof Error
              ? reason.message
              : "Could not load providers. Check that the Supercode server is running.",
          )
      })
      .finally(() => {
        if (!cancelled) setLoading(false)
      })
    return () => {
      cancelled = true
      mounted.current = false
    }
  }, [client, directory, retry])

  const finish = useCallback(
    async (name: string) => {
      if (!api || !mounted.current) return
      setConnected(name)
      setError("")
      setLoading(true)
      await refreshProviderModels(api, directory)
        .then(() => {
          if (mounted.current) onConnected()
        })
        .catch(() => {
          setError("Provider connected, but its models could not be refreshed. Retry to load the model list.")
        })
        .finally(() => setLoading(false))
    },
    [api, directory, onConnected],
  )

  const back = () => {
    setError("")
    if (method) {
      setMethod(undefined)
      return
    }
    setSelected(undefined)
    setCustom(false)
  }

  return (
    <Modal
      onClose={onClose}
      title={custom ? "Add custom provider" : selected ? `Connect ${selected.name}` : "Connect provider"}
      size="md"
      fitViewport
    >
      <div className="space-y-4 p-4 text-[13px] text-content">
        <p className="text-content/55">
          Connect model providers to Supercode. These connections are shared with the TUI.
        </p>
        {error ? (
          <p role="alert" className="whitespace-pre-wrap text-red-500">
            {error}
          </p>
        ) : null}
        {connected ? (
          <div className="space-y-3">
            <p role="status">
              {connected} connected. {loading ? "Refreshing models…" : ""}
            </p>
            {error ? (
              <button className={PROVIDER_BUTTON} onClick={() => void finish(connected)}>
                Retry model refresh
              </button>
            ) : null}
          </div>
        ) : loading ? (
          <p role="status">Loading providers…</p>
        ) : !api || (error && !integrations.length) ? (
          <button className={PROVIDER_BUTTON} onClick={() => setRetry((value) => value + 1)}>
            Retry connection
          </button>
        ) : custom ? (
          <CustomProviderForm client={api} onBack={back} onConnected={(name) => void finish(name)} />
        ) : selected && method ? (
          <ConnectProviderMethod
            key={`${selected.id}:${method.type === "key" ? "key" : method.id}`}
            client={api}
            integration={selected}
            method={method}
            directory={directory}
            onBack={back}
            onConnected={() => void finish(selected.name)}
          />
        ) : selected ? (
          <div className="space-y-2">
            {selected.connections.length ? (
              <p className="text-content/55">Already connected. Choose a method to add another account.</p>
            ) : null}
            {selected.methods
              .filter((entry): entry is ConnectMethod => entry.type !== "env")
              .map((entry) => (
                <button
                  key={entry.type === "key" ? "key" : entry.id}
                  className={`${PROVIDER_BUTTON} block w-full text-left`}
                  onClick={() => setMethod(entry)}
                >
                  {entry.type === "key" ? (entry.label ?? "API key") : entry.label}
                </button>
              ))}
            {selected.methods.filter((entry) => entry.type !== "env").length === 0 ? (
              <p>
                This provider uses environment variables:{" "}
                {selected.methods.flatMap((entry) => (entry.type === "env" ? entry.names : [])).join(", ")}. Configure
                them for the Supercode server, then restart it.
              </p>
            ) : null}
            <button className={PROVIDER_BUTTON} onClick={back}>
              Back
            </button>
          </div>
        ) : (
          <>
            <input
              autoFocus
              className={PROVIDER_INPUT}
              type="search"
              aria-label="Search providers"
              placeholder="Search providers"
              value={query}
              onChange={(event) => setQuery(event.target.value)}
            />
            <div className="max-h-72 space-y-1 overflow-y-auto" aria-label="Available providers">
              {integrations
                .filter((entry) => `${entry.name} ${entry.id}`.toLowerCase().includes(query.trim().toLowerCase()))
                .map((entry) => (
                  <button
                    key={entry.id}
                    className="flex w-full items-center justify-between rounded-lg px-3 py-2 text-left hover:bg-content/8"
                    onClick={() => setSelected(entry)}
                  >
                    <span>{entry.name}</span>
                    <span className="text-[11px] text-content/50">
                      {entry.connections.length ? "Connected · Add account" : "Connect"}
                    </span>
                  </button>
                ))}
              {!integrations.some((entry) =>
                `${entry.name} ${entry.id}`.toLowerCase().includes(query.trim().toLowerCase()),
              ) ? (
                <p className="px-3 py-2 text-content/55">No matching providers.</p>
              ) : null}
            </div>
            <button className={`${PROVIDER_BUTTON} w-full`} onClick={() => setCustom(true)}>
              Add custom provider
            </button>
          </>
        )}
      </div>
    </Modal>
  )
}

type Attempt =
  | { type: "oauth"; data: IntegrationOauthConnectOutput["data"] }
  | { type: "command"; data: { attemptID: string } }

function ConnectProviderMethod({
  client,
  integration,
  method,
  directory,
  onBack,
  onConnected,
}: {
  client: ProviderClient
  integration: IntegrationInfo
  method: ConnectMethod
  directory?: string
  onBack: () => void
  onConnected: () => void
}) {
  const fields = method.type === "command" ? [] : (method.form ?? [])
  const [values, setValues] = useState<FormAnswer>({})
  const [key, setKey] = useState("")
  const [label, setLabel] = useState("")
  const [code, setCode] = useState("")
  const [attempt, setAttempt] = useState<Attempt>()
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState("")
  const [message, setMessage] = useState("")
  const pending = useRef<Attempt | undefined>(undefined)
  const closed = useRef(false)
  const connected = useRef(onConnected)
  connected.current = onConnected
  const location = directory ? { directory } : undefined
  const answer = providerFormAnswer(fields, values)

  const cancel = useCallback(
    (value: Attempt) =>
      client.integration[value.type]
        .cancel({
          integrationID: integration.id,
          attemptID: value.data.attemptID,
          location: directory ? { directory } : undefined,
        })
        .catch(() => undefined),
    [client, integration.id, directory],
  )

  useEffect(() => {
    closed.current = false
    return () => {
      closed.current = true
      if (pending.current) void cancel(pending.current)
    }
  }, [cancel])

  useEffect(() => {
    if (!attempt) return
    let cancelled = false
    let timer: ReturnType<typeof setTimeout> | undefined
    const poll = async () => {
      const result = await client.integration[attempt.type].status({
        integrationID: integration.id,
        attemptID: attempt.data.attemptID,
        location: directory ? { directory } : undefined,
      })
      if (cancelled) return
      if (result.data.status === "pending") {
        if ("message" in result.data) setMessage(result.data.message ?? "")
        timer = setTimeout(() => void poll().catch(fail), 700)
        return
      }
      pending.current = undefined
      if (result.data.status === "complete") {
        connected.current()
        return
      }
      setError(result.data.status === "failed" ? result.data.message : "Authorization expired. Go back and try again.")
    }
    const fail = (reason: unknown) => {
      if (!cancelled)
        setError(reason instanceof Error ? reason.message : "Could not check authorization. Go back and retry.")
    }
    void poll().catch(fail)
    return () => {
      cancelled = true
      clearTimeout(timer)
    }
  }, [attempt, client, integration.id, directory])

  const submit = async () => {
    setError("")
    setBusy(true)
    try {
      if (method.type === "key") {
        await client.integration.connect.key({
          integrationID: integration.id,
          key: key.trim(),
          label: label.trim() || undefined,
          answer,
          location,
        })
        setKey("")
        if (!closed.current) connected.current()
        return
      }
      if (attempt?.type === "oauth" && attempt.data.mode === "code") {
        await client.integration.oauth.complete({
          integrationID: integration.id,
          attemptID: attempt.data.attemptID,
          code: code.trim(),
          location,
        })
        pending.current = undefined
        if (!closed.current) connected.current()
        return
      }
      const next: Attempt =
        method.type === "oauth"
          ? {
              type: "oauth",
              data: (
                await client.integration.oauth.connect({
                  integrationID: integration.id,
                  methodID: method.id,
                  answer,
                  label: label.trim() || undefined,
                  location,
                })
              ).data,
            }
          : {
              type: "command",
              data: (
                await client.integration.command.connect({
                  integrationID: integration.id,
                  methodID: method.id,
                  label: label.trim() || undefined,
                  location,
                })
              ).data,
            }
      if (closed.current) {
        await cancel(next)
        return
      }
      pending.current = next
      setAttempt(next)
      if (next.type === "oauth")
        void openUrl(next.data.url).catch(() =>
          setError("Could not open your browser. Copy the authorization URL below to continue."),
        )
    } catch (reason) {
      if (!closed.current) setError(reason instanceof Error ? reason.message : "Could not connect provider.")
    } finally {
      if (!closed.current) setBusy(false)
    }
  }

  return (
    <form
      className="space-y-4"
      onSubmit={(event) => {
        event.preventDefault()
        if (!busy) void submit()
      }}
    >
      {error ? (
        <p role="alert" className="whitespace-pre-wrap text-red-500">
          {error}
        </p>
      ) : null}
      {attempt ? (
        <>
          <p role="status">Waiting for authorization…</p>
          {attempt.type === "oauth" ? (
            <>
              <p className="whitespace-pre-wrap">{attempt.data.instructions}</p>
              <button
                type="button"
                className={PROVIDER_BUTTON}
                onClick={() =>
                  void openUrl(attempt.data.url).catch(() => setError("Copy the authorization URL into your browser."))
                }
              >
                Open browser
              </button>
              <input
                readOnly
                className={PROVIDER_INPUT}
                aria-label="Authorization URL"
                value={attempt.data.url}
                onFocus={(event) => event.target.select()}
              />
              {attempt.data.mode === "code" ? (
                <label className="block space-y-1.5">
                  <span>Authorization code</span>
                  <input
                    autoFocus
                    className={PROVIDER_INPUT}
                    value={code}
                    onChange={(event) => setCode(event.target.value)}
                    required
                  />
                </label>
              ) : null}
            </>
          ) : (
            <pre className="max-h-48 overflow-auto whitespace-pre-wrap">
              {message || "Complete the provider’s sign-in instructions."}
            </pre>
          )}
        </>
      ) : (
        <fieldset disabled={busy} className="space-y-4">
          <ProviderFields
            fields={fields}
            answer={answer}
            onChange={(name, value) => setValues((previous) => ({ ...previous, [name]: value }))}
            onError={setError}
          />
          {method.type === "key" ? (
            <label className="block space-y-1.5">
              <span>API key</span>
              <input
                autoFocus
                type="password"
                autoComplete="off"
                className={PROVIDER_INPUT}
                value={key}
                onChange={(event) => setKey(event.target.value)}
                required
              />
            </label>
          ) : null}
          {method.type === "command" ? (
            <p className="break-all text-content/60">
              Sign in using: <code>{method.command.join(" ")}</code>
            </p>
          ) : null}
          <label className="block space-y-1.5">
            <span>Account label (optional)</span>
            <input
              className={PROVIDER_INPUT}
              value={label}
              onChange={(event) => setLabel(event.target.value)}
              placeholder="Personal, work…"
            />
          </label>
        </fieldset>
      )}
      <div className="flex gap-2">
        <button type="button" className={PROVIDER_BUTTON} onClick={onBack}>
          Back
        </button>
        {!attempt || (attempt.type === "oauth" && attempt.data.mode === "code") ? (
          <button type="submit" className={PROVIDER_BUTTON} disabled={busy}>
            {busy ? "Connecting…" : attempt ? "Complete sign-in" : "Connect"}
          </button>
        ) : null}
      </div>
    </form>
  )
}
