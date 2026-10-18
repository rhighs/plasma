import type { ProviderProbeInput } from "@supercode/client"
import { useState } from "react"
import type { ProviderClient } from "../model/supercodeProviders"
import { PROVIDER_BUTTON, PROVIDER_INPUT } from "./ProviderFields"

const FORMATS: { value: ProviderProbeInput["package"]; label: string }[] = [
  { value: "@supercode/ai/providers/openai-compatible", label: "OpenAI Chat Completions" },
  { value: "@supercode/ai/providers/openai-compatible-responses", label: "OpenAI Responses" },
  { value: "@supercode/ai/providers/anthropic-compatible", label: "Anthropic Messages" },
]

type Model = { id: string; context: string; output: string; enabled: boolean }

export function CustomProviderForm({
  client,
  onBack,
  onConnected,
}: {
  client: ProviderClient
  onBack: () => void
  onConnected: (name: string) => void
}) {
  const [name, setName] = useState("")
  const [id, setId] = useState("")
  const [format, setFormat] = useState(FORMATS[0].value)
  const [url, setUrl] = useState("")
  const [key, setKey] = useState("")
  const [models, setModels] = useState<Model[]>([])
  const [manual, setManual] = useState("")
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState("")
  const [status, setStatus] = useState("")
  const [saved, setSaved] = useState(false)

  const probe = async () => {
    setBusy(true)
    setError("")
    setStatus("")
    try {
      const result = await client.provider.probe({ package: format, baseURL: url.trim(), key: key.trim() || undefined })
      if (!result.ok) throw new Error(result.error ?? `Provider returned HTTP ${result.status ?? "error"}`)
      setModels((previous) => [
        ...previous,
        ...result.models
          .filter((model) => !previous.some((entry) => entry.id === model.id))
          .map((model) => ({
            id: model.id,
            context: model.context ? String(model.context) : "",
            output: "",
            enabled: true,
          })),
      ])
      setStatus(
        `Connection successful. Found ${result.models.length} models. Select models and fill in any missing context limits.`,
      )
    } catch (reason) {
      setError(
        `${reason instanceof Error ? reason.message : "Could not discover models."} You can enter model IDs manually.`,
      )
    } finally {
      setBusy(false)
    }
  }

  const save = async () => {
    setBusy(true)
    setError("")
    try {
      if (!saved) {
        const baseURL = new URL(url.trim())
        if (!["http:", "https:"].includes(baseURL.protocol)) throw new Error("Enter an HTTP or HTTPS base URL.")
        if (!/^[a-z0-9][a-z0-9-]*$/.test(id))
          throw new Error("Use lowercase letters, digits, and hyphens for the provider ID.")
        const selected = models.filter((model) => model.enabled)
        if (!selected.length) throw new Error("Select at least one model, or add a model ID manually.")
        if (
          selected.some(
            (model) =>
              !Number.isInteger(Number(model.context)) ||
              Number(model.context) <= 0 ||
              (model.output && (!Number.isInteger(Number(model.output)) || Number(model.output) <= 0)),
          )
        ) {
          throw new Error(
            "Enter a positive context limit for every selected model. Output limits, when set, must be positive whole numbers.",
          )
        }
        const [config, integrations] = await Promise.all([client.config.global(), client.integration.list()])
        const providers = config.providers
        if (
          integrations.data.some((entry) => entry.id === id) ||
          (providers && typeof providers === "object" && !Array.isArray(providers) && id in providers)
        ) {
          throw new Error("That provider ID already exists. Choose a different ID.")
        }
        await client.config.update({
          providers: {
            [id]: {
              name: name.trim(),
              package: format,
              settings: { baseURL: url.trim(), discover: false },
              models: Object.fromEntries(
                selected.map((model) => [
                  model.id,
                  {
                    limit: {
                      context: Number(model.context),
                      ...(model.output ? { output: Number(model.output) } : {}),
                    },
                  },
                ]),
              ),
            },
          },
        })
        setSaved(true)
      }
      if (key.trim()) {
        await waitForIntegration(client, id)
        await client.integration.connect.key({ integrationID: id, key: key.trim() })
        setKey("")
      }
      onConnected(name.trim())
    } catch (reason) {
      setError(reason instanceof Error ? reason.message : "Could not save provider.")
    } finally {
      setBusy(false)
    }
  }

  return (
    <form
      className="space-y-4"
      onSubmit={(event) => {
        event.preventDefault()
        if (!busy) void save()
      }}
    >
      {error ? (
        <p role="alert" className="whitespace-pre-wrap text-red-500">
          {error}
        </p>
      ) : null}
      {status ? (
        <p role="status" className="text-content/60">
          {status}
        </p>
      ) : null}
      {saved ? <p role="status">Provider configuration saved. Retry connecting with your API key.</p> : null}
      <fieldset disabled={busy || saved} className="space-y-3">
        <label className="block space-y-1.5">
          <span>Provider name</span>
          <input
            className={PROVIDER_INPUT}
            value={name}
            required
            onChange={(event) => {
              setName(event.target.value)
              if (
                !id ||
                id ===
                  name
                    .toLowerCase()
                    .replace(/[^a-z0-9]+/g, "-")
                    .replace(/^-+|-+$/g, "")
              )
                setId(
                  event.target.value
                    .toLowerCase()
                    .replace(/[^a-z0-9]+/g, "-")
                    .replace(/^-+|-+$/g, ""),
                )
            }}
            placeholder="My local server"
          />
        </label>
        <label className="block space-y-1.5">
          <span>Provider ID</span>
          <input
            className={PROVIDER_INPUT}
            value={id}
            required
            pattern="[a-z0-9][a-z0-9-]*"
            onChange={(event) => setId(event.target.value)}
          />
        </label>
        <label className="block space-y-1.5">
          <span>API format</span>
          <select
            className={PROVIDER_INPUT}
            value={format}
            onChange={(event) => setFormat(FORMATS.find((entry) => entry.value === event.target.value)!.value)}
          >
            {FORMATS.map((entry) => (
              <option key={entry.value} value={entry.value}>
                {entry.label}
              </option>
            ))}
          </select>
        </label>
        <label className="block space-y-1.5">
          <span>Base URL</span>
          <input
            type="url"
            className={PROVIDER_INPUT}
            value={url}
            required
            onChange={(event) => setUrl(event.target.value)}
            placeholder="http://localhost:1234/v1"
          />
        </label>
      </fieldset>
      <label className="block space-y-1.5">
        <span>API key (optional for local providers)</span>
        <input
          type="password"
          autoComplete="off"
          className={PROVIDER_INPUT}
          disabled={busy}
          value={key}
          onChange={(event) => setKey(event.target.value)}
        />
      </label>
      {!saved ? (
        <fieldset disabled={busy} className="space-y-3">
          <button type="button" className={PROVIDER_BUTTON} disabled={!url.trim() || busy} onClick={() => void probe()}>
            {busy ? "Working…" : "Test connection and discover models"}
          </button>
          <div className="flex gap-2">
            <input
              aria-label="Model ID"
              className={PROVIDER_INPUT}
              value={manual}
              onChange={(event) => setManual(event.target.value)}
              placeholder="Model ID"
            />
            <button
              type="button"
              className={`${PROVIDER_BUTTON} shrink-0`}
              disabled={!manual.trim()}
              onClick={() => {
                if (!models.some((model) => model.id === manual.trim()))
                  setModels((previous) => [...previous, { id: manual.trim(), context: "", output: "", enabled: true }])
                setManual("")
              }}
            >
              Add model
            </button>
          </div>
          {models.length ? (
            <p className="text-[12px] text-content/55">Context and output limits are token counts.</p>
          ) : null}
          <div className="max-h-60 space-y-3 overflow-y-auto">
            {models.map((model) => (
              <div key={model.id} className="space-y-2 rounded-lg border border-stroke p-3">
                <label className="flex items-center gap-2">
                  <input
                    type="checkbox"
                    checked={model.enabled}
                    onChange={(event) =>
                      setModels((previous) =>
                        previous.map((entry) =>
                          entry.id === model.id ? { ...entry, enabled: event.target.checked } : entry,
                        ),
                      )
                    }
                  />
                  <span className="break-all">{model.id}</span>
                </label>
                <div className="flex gap-2">
                  <label className="min-w-0 flex-1 space-y-1">
                    <span>Context limit</span>
                    <input
                      type="number"
                      min="1"
                      step="1"
                      className={PROVIDER_INPUT}
                      aria-label={`${model.id} context limit`}
                      value={model.context}
                      required={model.enabled}
                      disabled={!model.enabled}
                      onChange={(event) =>
                        setModels((previous) =>
                          previous.map((entry) =>
                            entry.id === model.id ? { ...entry, context: event.target.value } : entry,
                          ),
                        )
                      }
                    />
                  </label>
                  <label className="min-w-0 flex-1 space-y-1">
                    <span>Output limit (optional)</span>
                    <input
                      type="number"
                      min="1"
                      step="1"
                      className={PROVIDER_INPUT}
                      aria-label={`${model.id} output limit`}
                      value={model.output}
                      disabled={!model.enabled}
                      onChange={(event) =>
                        setModels((previous) =>
                          previous.map((entry) =>
                            entry.id === model.id ? { ...entry, output: event.target.value } : entry,
                          ),
                        )
                      }
                    />
                  </label>
                </div>
              </div>
            ))}
          </div>
        </fieldset>
      ) : null}
      <p className="text-[12px] text-content/55">
        Saved in the Supercode server’s global configuration. API keys use its credential store.
      </p>
      <div className="flex gap-2">
        <button type="button" className={PROVIDER_BUTTON} disabled={busy} onClick={onBack}>
          Back
        </button>
        <button className={PROVIDER_BUTTON} type="submit" disabled={busy}>
          {busy ? "Saving…" : saved ? "Retry connection" : "Save provider"}
        </button>
      </div>
    </form>
  )
}

async function waitForIntegration(client: ProviderClient, id: string) {
  for (let attempt = 0; attempt < 50; attempt++) {
    if ((await client.integration.list()).data.some((entry) => entry.id === id)) return
    await new Promise((resolve) => setTimeout(resolve, 100))
  }
  throw new Error("Provider configuration saved, but the provider has not loaded yet. Retry the connection.")
}
