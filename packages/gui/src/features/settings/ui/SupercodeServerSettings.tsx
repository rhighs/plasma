import type { ConfigSettingsSummary, ConfigUpdateSafeSettingsInput } from "@supercode/client"
import { useEffect, useState, useSyncExternalStore } from "react"
import { SecondaryButton } from "../../../shared/ui/SecondaryButton"
import {
  getHarnessAvailabilitySnapshot,
  subscribeHarnessAvailability,
} from "../../../integrations/harness/core/availabilityState"
import {
  createSupercodeTransport,
  type SupercodeCatalog,
  type SupercodeTransport,
} from "../../../integrations/harness/providers/supercode/supercodeTransport"

type Draft = { model: string; fast: string; standard: string; strong: string; agents: Record<string, string> }

const key = (ref?: { providerID: string; id: string; variant?: string }) =>
  ref ? `${ref.providerID}/${ref.id}${ref.variant ? `#${ref.variant}` : ""}` : ""

const ref = (value: string) => {
  if (!value) return null
  const [model, variant] = value.split("#")
  const slash = model.indexOf("/")
  return { providerID: model.slice(0, slash), id: model.slice(slash + 1), ...(variant ? { variant } : {}) }
}

function draftFrom(summary: ConfigSettingsSummary): Draft {
  return {
    model: key(summary.globalModel),
    fast: key(summary.tiers.find((entry) => entry.tier === "fast")?.globalModel),
    standard: key(summary.tiers.find((entry) => entry.tier === "standard")?.globalModel),
    strong: key(summary.tiers.find((entry) => entry.tier === "strong")?.globalModel),
    agents: Object.fromEntries(summary.agents.map((agent) => [agent.id, key(agent.globalModel)])),
  }
}

export function SupercodeServerSettings({
  directory,
  transport,
}: {
  directory?: string
  transport?: Pick<SupercodeTransport, "connect" | "settings" | "catalog" | "updateSettings">
}) {
  const [client] = useState(() => transport ?? createSupercodeTransport())
  const connectionRevision = useSyncExternalStore(subscribeHarnessAvailability, getHarnessAvailabilitySnapshot)
  const [summary, setSummary] = useState<ConfigSettingsSummary>()
  const [catalog, setCatalog] = useState<SupercodeCatalog>()
  const [draft, setDraft] = useState<Draft>()
  const [status, setStatus] = useState<"loading" | "ready" | "saving" | "error">("loading")
  const [error, setError] = useState("")
  const [refresh, setRefresh] = useState(0)

  useEffect(() => {
    let active = true
    setSummary(undefined)
    setCatalog(undefined)
    setStatus("loading")
    setError("")
    void (async () => {
      if ((await client.connect()) !== "connected") throw new Error("Supercode server is unavailable")
      return Promise.all([client.settings(directory), client.catalog(directory)])
    })()
      .then(([settings, models]) => {
        if (!active) return
        setSummary(settings)
        setCatalog(models)
        setDraft(draftFrom(settings))
        setStatus("ready")
      })
      .catch((cause: unknown) => {
        if (!active) return
        setError(cause instanceof Error ? cause.message : "Could not load server settings")
        setStatus("error")
      })
    return () => {
      active = false
    }
  }, [directory, refresh, connectionRevision, client])

  const original = summary && draftFrom(summary)
  const changed = draft && original && JSON.stringify(draft) !== JSON.stringify(original)
  const choices =
    catalog?.models.flatMap((model) => [
      {
        value: `${model.providerID}/${model.id}`,
        label: `${model.name} · ${catalog.providers.find((provider) => provider.id === model.providerID)?.name ?? model.providerID}`,
      },
      ...model.variants.map((variant) => ({
        value: `${model.providerID}/${model.id}#${variant}`,
        label: `${model.name} · ${variant}`,
      })),
    ]) ?? []
  const options = [{ value: "", label: "Not set (use server default)" }, ...choices]
  const save = async () => {
    if (!draft || !original) return
    setStatus("saving")
    setError("")
    const tiers = Object.fromEntries(
      (["fast", "standard", "strong"] as const)
        .filter((tier) => draft[tier] !== original[tier])
        .map((tier) => [tier, ref(draft[tier])]),
    )
    const agents = Object.fromEntries(
      Object.entries(draft.agents)
        .filter(([id, model]) => model !== original.agents[id])
        .map(([id, model]) => [id, { model: ref(model) }]),
    )
    const patch: ConfigUpdateSafeSettingsInput = {
      ...(draft.model !== original.model ? { model: ref(draft.model) } : {}),
      ...(Object.keys(tiers).length ? { model_tiers: tiers } : {}),
      ...(Object.keys(agents).length ? { agents } : {}),
    }
    try {
      await client.updateSettings(patch)
      const updated = await client.settings(directory)
      setSummary(updated)
      setDraft(draftFrom(updated))
      setStatus("ready")
    } catch (cause) {
      setError(cause instanceof Error ? cause.message : "Could not save settings")
      setStatus("error")
    }
  }

  return (
    <section
      aria-label="Supercode server settings"
      className="space-y-3 rounded-xl border border-content/10 p-4 text-[12px]"
    >
      <div className="flex items-center justify-between">
        <div>
          <h3 className="font-medium text-content">Supercode server settings</h3>
          <p className="text-content/55">
            Location-effective models. Only safe global model preferences can be saved here; project config remains
            read-only.
          </p>
        </div>
        <SecondaryButton onClick={() => setRefresh((value) => value + 1)}>Refresh</SecondaryButton>
      </div>
      {status === "loading" ? <p role="status">Loading server settings…</p> : null}
      {error ? (
        <p role="alert" className="text-red-400">
          {error}
        </p>
      ) : null}
      {summary && draft ? (
        <>
          <p>
            Effective model: {key(summary.model) || "No configured model"} ({summary.modelSource})
            {summary.globalDiffers ? " · A project override takes priority over the global preference" : ""}
          </p>
          <div className="grid gap-2 sm:grid-cols-2">
            {(["model", "fast", "standard", "strong"] as const).map((field) => (
              <label key={field} className="flex flex-col gap-1 text-content/70">
                {field === "model" ? "Default model" : `${field[0].toUpperCase()}${field.slice(1)} model`}
                {field !== "model" && summary.tiers.find((item) => item.tier === field)?.globalDiffers
                  ? ` · Effective: ${key(summary.tiers.find((item) => item.tier === field)?.model)} (project override)`
                  : ""}
                <select
                  aria-label={field === "model" ? "Global default model" : `${field} tier`}
                  value={draft[field]}
                  disabled={status === "saving"}
                  onChange={(event) => setDraft((value) => value && { ...value, [field]: event.target.value })}
                  className="rounded-md border border-content/20 bg-background-base px-2 py-1 text-content focus-visible:outline-2 focus-visible:outline-accent"
                >
                  {options.map((option) => (
                    <option key={option.value} value={option.value}>
                      {option.label}
                    </option>
                  ))}
                </select>
              </label>
            ))}
            {summary.agents.map((agent) => (
              <label key={agent.id} className="flex flex-col gap-1 text-content/70">
                {`${agent.id[0].toUpperCase()}${agent.id.slice(1)} agent`}
                {agent.globalDiffers ? ` · Effective: ${key(agent.model)} (project override)` : ""}
                <select
                  aria-label={`${agent.id} agent model`}
                  value={draft.agents[agent.id] ?? ""}
                  disabled={status === "saving"}
                  onChange={(event) =>
                    setDraft(
                      (value) => value && { ...value, agents: { ...value.agents, [agent.id]: event.target.value } },
                    )
                  }
                  className="rounded-md border border-content/20 bg-background-base px-2 py-1 text-content focus-visible:outline-2 focus-visible:outline-accent"
                >
                  {options.map((option) => (
                    <option key={option.value} value={option.value}>
                      {option.label}
                    </option>
                  ))}
                </select>
              </label>
            ))}
          </div>
          <div className="flex gap-3">
            <SecondaryButton disabled={!changed || status === "saving"} onClick={() => void save()}>
              Save global settings
            </SecondaryButton>
            <SecondaryButton
              disabled={!changed || status === "saving"}
              onClick={() => {
                setDraft(draftFrom(summary))
                setError("")
                setStatus("ready")
              }}
            >
              Cancel
            </SecondaryButton>
          </div>
          <p className="text-content/50">
            Secrets, MCP credentials, project overrides, and unsupported settings are managed in the server CLI.
          </p>
        </>
      ) : null}
    </section>
  )
}
