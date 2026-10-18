import type { FormAnswer, FormField, FormValue } from "@supercode/client"
import { openUrl } from "@tauri-apps/plugin-opener"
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
    return (
      <label key={field.key} className="block space-y-1.5 text-[13px] text-content">
        <span>
          {field.title ?? field.key}
          {field.required ? " *" : ""}
        </span>
        {field.description ? <span className="block text-[12px] text-content/55">{field.description}</span> : null}
        {field.type === "boolean" ? (
          <input
            type="checkbox"
            checked={value === true}
            onChange={(event) => onChange(field.key, event.target.checked)}
          />
        ) : field.type === "multiselect" ? (
          <>
            <select
              multiple
              className={PROVIDER_INPUT}
              value={Array.isArray(value) ? value : []}
              required={field.required}
              onChange={(event) =>
                onChange(
                  field.key,
                  Array.from(event.target.selectedOptions, (option) => option.value),
                )
              }
            >
              {field.options.map((option) => (
                <option key={option.value} value={option.value}>
                  {option.label}
                </option>
              ))}
              {field.custom && Array.isArray(value)
                ? value
                    .filter((entry) => !field.options.some((option) => option.value === entry))
                    .map((entry) => (
                      <option key={entry} value={entry}>
                        {entry}
                      </option>
                    ))
                : null}
            </select>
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
          </>
        ) : field.type === "string" && field.options?.length && !field.custom ? (
          <select
            className={PROVIDER_INPUT}
            value={String(value ?? "")}
            required={field.required}
            onChange={(event) => onChange(field.key, event.target.value)}
          >
            <option value="">Choose an option</option>
            {field.options.map((option) => (
              <option key={option.value} value={option.value}>
                {option.label}
              </option>
            ))}
          </select>
        ) : (
          <>
            <input
              className={PROVIDER_INPUT}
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
              list={field.type === "string" && field.options?.length ? `provider-${field.key}` : undefined}
              onChange={(event) =>
                onChange(
                  field.key,
                  field.type === "string" || event.target.value === ""
                    ? event.target.value
                    : Number(event.target.value),
                )
              }
            />
            {field.type === "string" && field.options?.length ? (
              <datalist id={`provider-${field.key}`}>
                {field.options.map((option) => (
                  <option key={option.value} value={option.value}>
                    {option.label}
                  </option>
                ))}
              </datalist>
            ) : null}
          </>
        )}
      </label>
    )
  })
}
