import { RotateCcw } from "../../../shared/ui/icons"
import { playCue } from "../model/sounds"
import { createContext, useContext, type ReactNode } from "react"

export const settingDomId = (id: string) => `setting-${id}`

export const RevealedSetting = createContext<string | null>(null)

/** A titled card of related settings, so a page reads as topics instead of one long list of switches. */
export function Group({
  id,
  title,
  description,
  action,
  children,
}: {
  /** Matches a `SETTINGS_INDEX` id when the whole card is the search target. */
  id?: string
  title: ReactNode
  description?: string
  action?: ReactNode
  children: ReactNode
}) {
  const revealed = useContext(RevealedSetting)
  const flash = id != null && revealed === id

  return (
    <section id={id ? settingDomId(id) : undefined} data-setting-id={id} className="pt-8 first:pt-0">
      <div className="flex items-end gap-4 pb-2.5">
        <div className="min-w-0 flex-1">
          <h2 className="text-[13px] font-semibold text-content">{title}</h2>
          {description ? <p className="mt-1 text-[12px] leading-relaxed text-content/45">{description}</p> : null}
        </div>
        {action ? <div className="shrink-0 pb-0.5">{action}</div> : null}
      </div>
      <div
        className={`overflow-hidden rounded-xl border bg-content/3 transition-colors ${
          flash ? "border-accent/60" : "border-content/10"
        }`}
      >
        {children}
      </div>
    </section>
  )
}

export function Row({
  id,
  label,
  description,
  modified = false,
  onReset,
  scope,
  children,
}: {
  /** Matches a `SETTINGS_INDEX` id so search can scroll here. */
  id?: string
  label: ReactNode
  description?: string
  modified?: boolean
  onReset?: () => void
  scope?: "device" | "user" | "project"
  children?: ReactNode
}) {
  const revealed = useContext(RevealedSetting)
  const flash = id != null && revealed === id

  return (
    <div
      id={id ? settingDomId(id) : undefined}
      data-setting-id={id}
      className={`settings-row flex items-start gap-6 border-b border-content/5 px-4 py-3.5 transition-colors last:border-b-0 ${
        flash ? "bg-accent/10" : ""
      }`}
    >
      <div className="min-w-0 flex-1">
        <div className="flex items-center gap-2 text-[13px] font-medium text-content">
          {label}
          {scope ? (
            <span className="rounded border border-content/10 px-1 text-[10px] font-normal uppercase tracking-wide text-content/45">
              {scope}
            </span>
          ) : null}
        </div>
        {description ? <p className="mt-1 text-[12px] leading-relaxed text-content/45">{description}</p> : null}
      </div>
      <div className="settings-row-control flex min-w-0 max-w-[60%] shrink-0 flex-wrap items-center justify-end gap-2">
        {modified && onReset ? (
          <button
            type="button"
            title="Reset to default"
            aria-label={`Reset ${typeof label === "string" ? label : (id ?? "setting")}`}
            onClick={onReset}
            className="grid size-6 place-items-center rounded-md text-content/40 hover:bg-content/10 hover:text-content focus-visible:outline-2 focus-visible:outline-accent"
          >
            <RotateCcw className="size-3.5" strokeWidth={1.75} />
          </button>
        ) : null}
        {children}
      </div>
    </div>
  )
}

export function Toggle({
  label,
  on,
  onChange,
  disabled = false,
}: {
  label: string
  on: boolean
  onChange: (on: boolean) => void
  disabled?: boolean
}) {
  return (
    <button
      type="button"
      role="switch"
      aria-label={label}
      aria-checked={on}
      disabled={disabled}
      onClick={() => {
        onChange(!on)
        playCue("switch")
      }}
      className={`relative h-5 w-9 shrink-0 rounded-full transition-colors motion-reduce:transition-none focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-accent disabled:cursor-not-allowed disabled:opacity-40 ${
        on ? "bg-accent" : "bg-selection-strong"
      }`}
    >
      <span
        className={`absolute top-0.5 size-4 rounded-full bg-white transition-[left] motion-reduce:transition-none ${on ? "left-4.5" : "left-0.5"}`}
      />
    </button>
  )
}
