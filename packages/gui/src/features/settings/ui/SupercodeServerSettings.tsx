import type { ConfigSettingsSummary, ConfigUpdateSafeSettingsInput } from "@supercode/client"
import { useEffect, useState } from "react"
import { SearchableSelect } from "../../../shared/ui/SearchableSelect"
import { SecondaryButton } from "../../../shared/ui/SecondaryButton"
import { Group, Row } from "./SettingsParts"
import {
  createSupercodeTransport,
  SUPERCODE_CONNECTION_CHANGE_EVENT,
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
  const [connectionRevision, setConnectionRevision] = useState(0)
  const [summary, setSummary] = useState<ConfigSettingsSummary>()
  const [catalog, setCatalog] = useState<SupercodeCatalog>()
  const [draft, setDraft] = useState<Draft>()
  const [status, setStatus] = useState<"loading" | "ready" | "saving" | "error">("loading")
  const [error, setError] = useState("")
  const [refresh, setRefresh] = useState(0)

  useEffect(() => {
    const onConnection = () => setConnectionRevision((value) => value + 1)
    window.addEventListener(SUPERCODE_CONNECTION_CHANGE_EVENT, onConnection)
    return () => window.removeEventListener(SUPERCODE_CONNECTION_CHANGE_EVENT, onConnection)
  }, [])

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

  const pick = (label: string, val: string, set: (next: string) => void) => (
    <SearchableSelect
      label={label}
      variant="row"
      value={val}
      options={options}
      disabled={status === "saving"}
      onChange={set}
    />
  )
  const note = (item?: { globalDiffers: boolean; model?: Parameters<typeof key>[0] }) =>
    item?.globalDiffers ? `Effective: ${key(item.model)} (project override)` : undefined

  return (
    <Group
      title="Supercode server"
      description="Models for this project. Global defaults save here; project config is read-only."
      action={<SecondaryButton onClick={() => setRefresh((value) => value + 1)}>Refresh</SecondaryButton>}
    >
      {status === "loading" ? <Row label="Loading server settings…" /> : null}
      {error ? (
        <Row
          label={
            <span role="alert" className="text-danger">
              {error}
            </span>
          }
        />
      ) : null}
      {summary && draft ? (
        <>
          <Row
            label="Effective model"
            description={
              summary.globalDiffers ? "A project override takes precedence over the global default" : undefined
            }
          >
            <span className="text-[12px] text-content/70">
              {key(summary.model) || "No configured model"} ({summary.modelSource})
            </span>
          </Row>
          <Row label="Default model">
            {pick("Global default model", draft.model, (next) =>
              setDraft((value) => value && { ...value, model: next }),
            )}
          </Row>
          {(["fast", "standard", "strong"] as const).map((tier) => (
            <Row
              key={tier}
              label={`${tier[0].toUpperCase()}${tier.slice(1)} model`}
              description={note(summary.tiers.find((item) => item.tier === tier))}
            >
              {pick(`${tier} tier`, draft[tier], (next) => setDraft((value) => value && { ...value, [tier]: next }))}
            </Row>
          ))}
          {summary.agents.map((agent) => (
            <Row
              key={agent.id}
              label={`${agent.id[0].toUpperCase()}${agent.id.slice(1)} agent`}
              description={note(agent)}
            >
              {pick(`${agent.id} agent model`, draft.agents[agent.id] ?? "", (next) =>
                setDraft((value) => value && { ...value, agents: { ...value.agents, [agent.id]: next } }),
              )}
            </Row>
          ))}
          <Row
            label="Global settings"
            description="Secrets, MCP credentials and project overrides are managed in the server CLI."
          >
            <SecondaryButton disabled={!changed || status === "saving"} onClick={() => void save()}>
              Save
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
          </Row>
        </>
      ) : null}
    </Group>
  )
}
