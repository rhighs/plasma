import type { ThemeEntry, ThemeList } from "@supercode/client"
import { useEffect, useState } from "react"
import { SecondaryButton } from "../../../shared/ui/SecondaryButton"
import {
  createSupercodeTransport,
  SUPERCODE_CONNECTION_CHANGE_EVENT,
  type SupercodeTransport,
} from "../../../integrations/harness/providers/supercode/supercodeTransport"
import {
  SCHEME_CHANGE_EVENT,
  commitColorThemeEntry,
  previewColorThemeEntry,
  revertColorTheme,
} from "../model/appearance"
import { activeColorTheme, committedColorTheme } from "../model/colorTheme"

type Props = { transport?: Pick<SupercodeTransport, "connect" | "themes"> }

export function ColorThemeSettings({ transport }: Props) {
  const [client] = useState(() => transport ?? createSupercodeTransport())
  const [revision, setRevision] = useState(0)
  const [list, setList] = useState<ThemeList>()
  const [error, setError] = useState("")
  const [previewId, setPreviewId] = useState<string | null>(() => activeColorTheme()?.id ?? null)
  const [savedId, setSavedId] = useState<string | null>(() => committedColorTheme()?.id ?? null)

  useEffect(() => {
    const onConnection = () => setRevision((value) => value + 1)
    window.addEventListener(SUPERCODE_CONNECTION_CHANGE_EVENT, onConnection)
    return () => window.removeEventListener(SUPERCODE_CONNECTION_CHANGE_EVENT, onConnection)
  }, [])

  useEffect(() => {
    let live = true
    setError("")
    void client
      .connect()
      .then((state) => {
        if (state !== "connected") throw new Error("unavailable")
        return client.themes()
      })
      .then((next) => live && setList(next))
      .catch(() => live && setError("Themes unavailable. Check the server connection."))
    return () => {
      live = false
    }
  }, [client, revision])

  useEffect(() => {
    const sync = () => {
      setPreviewId(activeColorTheme()?.id ?? null)
      setSavedId(committedColorTheme()?.id ?? null)
    }
    window.addEventListener(SCHEME_CHANGE_EVENT, sync)
    return () => {
      window.removeEventListener(SCHEME_CHANGE_EVENT, sync)
      revertColorTheme()
    }
  }, [])

  const preview = (entry: ThemeEntry | null) => {
    setPreviewId(entry?.id ?? null)
    previewColorThemeEntry(entry)
  }
  const apply = () => {
    const entry = list?.themes.find((t) => t.id === previewId) ?? null
    commitColorThemeEntry(entry)
    setSavedId(entry?.id ?? null)
  }
  const revert = () => {
    revertColorTheme()
    setPreviewId(savedId)
  }
  const dirty = previewId !== savedId

  return (
    <div className="flex w-full max-w-md flex-col gap-2">
      <div role="radiogroup" aria-label="Color theme" className="flex flex-col gap-1">
        <Option label="Default" detail="Built-in" checked={previewId === null} onSelect={() => preview(null)} />
        {list?.themes.map((t) => (
          <Option
            key={t.id}
            label={t.id}
            detail={detail(t)}
            warning={t.issues.length > 0 ? t.issues.join("; ") : undefined}
            checked={previewId === t.id}
            onSelect={() => preview(t)}
          />
        ))}
      </div>
      {previewId && list && !list.themes.some((t) => t.id === previewId) ? (
        <p className="text-[12px] text-content/60">The selected theme is no longer installed on this server.</p>
      ) : null}
      {error ? (
        <p role="status" className="text-[12px] text-content/60">
          {error}
        </p>
      ) : null}
      {list?.invalid.map((t) => (
        <p key={t.id} className="text-[12px] text-content/60">
          {t.id} was skipped: {t.message}
        </p>
      ))}
      <div className="flex gap-2">
        <SecondaryButton disabled={!dirty} onClick={apply}>
          Apply
        </SecondaryButton>
        <SecondaryButton disabled={!dirty} onClick={revert}>
          Revert
        </SecondaryButton>
      </div>
    </div>
  )
}

function detail(t: ThemeEntry) {
  const origin = t.source === "extension" ? `Extension ${t.extension ?? ""}`.trim() : "Your themes"
  return `${origin}, ${t.modes.join(" and ")}`
}

function Option({
  label,
  detail,
  warning,
  checked,
  onSelect,
}: {
  label: string
  detail: string
  warning?: string | undefined
  checked: boolean
  onSelect: () => void
}) {
  return (
    <button
      type="button"
      role="radio"
      aria-checked={checked}
      onClick={onSelect}
      className={`flex flex-col rounded-md border px-2.5 py-1.5 text-left text-[12px] focus-visible:outline-2 focus-visible:outline-accent ${
        checked ? "border-accent bg-selection" : "border-content/10 hover:bg-selection-subtle"
      }`}
    >
      <span className="text-content">{label}</span>
      <span className="text-content/60">{detail}</span>
      {warning ? <span className="text-content/60">Low contrast: {warning}</span> : null}
    </button>
  )
}
