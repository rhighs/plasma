import type { FormAnswer, FormField, FormValue } from "@supercode/client"
import { openUrl } from "@tauri-apps/plugin-opener"
import { SearchableSelect } from "../../../shared/ui/SearchableSelect"
import { providerFieldVisible } from "../model/supercodeProviders"

export const PROVIDER_INPUT =
  "w-full rounded-lg border border-stroke bg-background-base px-3 py-2 text-[13px] text-content outline-none focus:border-accent"
export const PROVIDER_BUTTON =
  "rounded-lg bg-content/8 px-3 py-2 text-[13px] text-content hover:bg-content/12 disabled:opacity-40"

export function ProviderFields({
  fields,
  answer,
  onChange,
  onError,
}: {
  fields: readonly FormField[]
  answer: FormAnswer
  onChange: (key: string, value: FormValue) => void
  onError: (error: string) => void
}) {
  return fields.map((field) => {
    if (field.type === "external") {
      return (
        <button
          key={field.key}
          type="button"
          className={PROVIDER_BUTTON}
          onClick={() => void openUrl(field.url).catch(() => onError(`Open this URL in your browser: ${field.url}`))}
        >
          {field.title ?? "Open provider instructions"}
        </button>
      )
    }
    if (field.hidden || !providerFieldVisible(field, answer)) return null
    const value = answer[field.key]
    const stringValue = typeof value === "string" ? value : ""
    return (
      <div key={field.key} className="block space-y-1.5 text-[13px] text-content">
        <span id={`provider-${field.key}-label`}>
          {field.title ?? field.key}
          {field.required ? " *" : ""}
        </span>
        {field.description ? <span className="block text-[12px] text-content/55">{field.description}</span> : null}
        {field.type === "boolean" ? (
          <input
            type="checkbox"
            aria-labelledby={`provider-${field.key}-label`}
            className="size-4"
            checked={value === true}
            onChange={(event) => onChange(field.key, event.target.checked)}
          />
        ) : field.type === "multiselect" ? (
          <div className="space-y-2">
            <SearchableSelect
              label={field.title ?? field.key}
              multiple
              value={Array.isArray(value) ? value : []}
              required={field.required}
              placeholder="Choose options"
              options={[
                ...field.options,
                ...(field.custom && Array.isArray(value)
                  ? value
                      .filter((entry) => !field.options.some((option) => option.value === entry))
                      .map((entry) => ({ value: entry, label: entry }))
                  : []),
              ]}
              onChange={(next) => onChange(field.key, Array.isArray(next) ? next : [next])}
            />
            {field.custom ? (
              <input
                className={PROVIDER_INPUT}
                aria-label={`Custom ${field.title ?? field.key}`}
                placeholder="Add a value and press Enter"
                onKeyDown={(event) => {
                  if (event.key !== "Enter") return
                  event.preventDefault()
                  const entry = event.currentTarget.value.trim()
                  if (entry) onChange(field.key, [...new Set([...(Array.isArray(value) ? value : []), entry])])
                  event.currentTarget.value = ""
                }}
              />
            ) : null}
          </div>
        ) : field.type === "string" && field.options?.length && field.custom ? (
          <div className="space-y-2">
            <SearchableSelect
              label={`Suggestions for ${field.title ?? field.key}`}
              value={stringValue}
              options={[
                ...(field.required ? [] : [{ value: "", label: "None" }]),
                ...field.options,
                ...(stringValue && !field.options.some((option) => option.value === stringValue)
                  ? [{ value: stringValue, label: stringValue }]
                  : []),
              ]}
              onChange={(next) => onChange(field.key, next)}
            />
            <input
              className={PROVIDER_INPUT}
              aria-labelledby={`provider-${field.key}-label`}
              type={field.format === "email" ? "email" : field.format === "uri" ? "url" : "text"}
              value={stringValue}
              required={field.required}
              minLength={field.minLength}
              maxLength={field.maxLength}
              pattern={field.pattern}
              placeholder={field.placeholder}
              onChange={(event) => onChange(field.key, event.target.value)}
            />
          </div>
        ) : field.type === "string" && field.options?.length ? (
          <SearchableSelect
            label={field.title ?? field.key}
            value={stringValue}
            required={field.required}
            options={[...(field.required ? [] : [{ value: "", label: "None" }]), ...field.options]}
            onChange={(next) => onChange(field.key, next)}
          />
        ) : (
          <>
            <input
              className={PROVIDER_INPUT}
              aria-labelledby={`provider-${field.key}-label`}
              type={
                field.type === "string"
                  ? field.format === "email"
                    ? "email"
                    : field.format === "uri"
                      ? "url"
                      : "text"
                  : "number"
              }
              value={typeof value === "string" || typeof value === "number" ? value : ""}
              required={field.required}
              min={field.type !== "string" ? field.minimum : undefined}
              max={field.type !== "string" ? field.maximum : undefined}
              step={field.type === "integer" ? 1 : "any"}
              minLength={field.type === "string" ? field.minLength : undefined}
              maxLength={field.type === "string" ? field.maxLength : undefined}
              pattern={field.type === "string" ? field.pattern : undefined}
              placeholder={field.type === "string" ? field.placeholder : undefined}
              onChange={(event) =>
                onChange(
                  field.key,
                  field.type === "string" || event.target.value === ""
                    ? event.target.value
                    : Number(event.target.value),
                )
              }
            />
          </>
        )}
      </div>
    )
  })
}
