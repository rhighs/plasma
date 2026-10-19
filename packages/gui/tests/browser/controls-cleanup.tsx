import type { FormAnswer, FormField, FormValue } from "@supercode/client"
import { StrictMode, useEffect, useState } from "react"
import { createRoot } from "react-dom/client"
import { ProviderFields } from "../../src/features/providers/ui/ProviderFields"
import { McpServerPicker } from "../../src/features/sessions/ui/McpServerPicker"
import { SearchableSelect } from "../../src/shared/ui/SearchableSelect"
import "../../src/styles/index.css"

const selectOptions = [
  { value: "alpha", label: "Alpha" },
  { value: "alpine", label: "Alpine" },
  { value: "bravo", label: "Bravo" },
  ...Array.from({ length: 18 }, (_, index) => ({ value: `option-${index}`, label: `Option ${index + 1}` })),
]

function Fixture() {
  const [value, setValue] = useState("alpha")
  const [dark, setDark] = useState(false)
  const [submitted, setSubmitted] = useState(0)
  const [mcpOpen, setMcpOpen] = useState(false)
  const [answer, setAnswer] = useState<FormAnswer>({
    region: "person@example.com",
    tags: ["stable", "private"],
    requiredChoice: "",
  })
  useEffect(() => {
    document.documentElement.classList.toggle("theme-light", !dark)
  }, [dark])
  return (
    <main className="min-h-screen bg-background-base p-8 text-content">
      <button type="button" onClick={() => setDark((current) => !current)}>
        Toggle theme
      </button>
      <div className="mt-4 max-w-sm space-y-4">
        <button type="button">Before select</button>
        <SearchableSelect
          label="Fixture format"
          value={value}
          options={selectOptions}
          searchable={false}
          onChange={(next) => setValue(next as string)}
        />
        <button type="button">After select</button>
        <SearchableSelect
          label="Disabled format"
          value="alpha"
          options={[{ value: "alpha", label: "Alpha" }]}
          disabled
          onChange={() => {}}
        />
        <input
          aria-label="Editing"
          className="w-full rounded border border-stroke bg-background-base px-2 py-1"
          value="editable"
          readOnly
        />
        <button type="button" aria-disabled="true">
          <span>Aria disabled</span>
        </button>
        <div inert>
          <span>Inert content</span>
        </div>
        <div inert>
          <button type="button">
            <span>Inert button</span>
          </button>
        </div>
        <label className="flex items-center gap-2">
          <input type="checkbox" className="size-4" defaultChecked />
          Fixture checkbox
        </label>
        <input aria-label="Unstyled checkbox" type="checkbox" className="appearance-none" defaultChecked />
        <fieldset disabled>
          <legend>
            <button type="button">Legend action</button>
          </legend>
          <button type="button">Disabled fieldset action</button>
        </fieldset>
        <form
          aria-label="Provider form"
          onSubmit={(event) => {
            event.preventDefault()
            setSubmitted((current) => current + 1)
          }}
        >
          <ProviderFields
            fields={
              [
                {
                  key: "region",
                  title: "Provider region",
                  type: "string",
                  format: "email",
                  options: [{ value: "us-east@example.com", label: "US East" }],
                  custom: true,
                },
                {
                  key: "tags",
                  title: "Provider tags",
                  type: "multiselect",
                  options: [{ value: "stable", label: "Stable" }],
                  custom: true,
                },
                {
                  key: "requiredChoice",
                  title: "Required choice",
                  type: "string",
                  required: true,
                  options: [{ value: "chosen", label: "Chosen" }],
                },
              ] satisfies FormField[]
            }
            answer={answer}
            onChange={(key, next) => setAnswer((current) => ({ ...current, [key]: next as FormValue }))}
            onError={() => {}}
          />
          <button type="submit">Submit provider</button>
          <output aria-label="Submit count">{submitted}</output>
        </form>
        <form aria-label="Disabled required form">
          <fieldset disabled>
            <input required aria-label="Disabled required" />
          </fieldset>
        </form>
        <div className="cursor-col-resize" data-resize>
          Resize
        </div>
        <button type="button" className="cursor-grab active:cursor-grabbing" data-grab>
          Drag
        </button>
        <details>
          <summary className="cursor-default">Fixture summary</summary>
        </details>
        <header data-tauri-drag-region className="h-8 rounded bg-content/5">
          <button type="button" data-tauri-drag-region="false">
            <span>Titlebar action</span>
          </button>
        </header>
        <div className="relative rounded-lg border border-content/10 p-3">
          <label className="block text-xs text-content/65" htmlFor="mcp-fixture-draft">
            Message draft
          </label>
          <textarea
            id="mcp-fixture-draft"
            className="mt-1 w-full rounded-md border border-stroke bg-background-base p-2"
            defaultValue="Unsent draft"
          />
          <button
            type="button"
            aria-label="Inspect MCP servers"
            onClick={() => setMcpOpen(!mcpOpen)}
            className="mt-2 rounded-md bg-selection px-2 py-1 text-xs focus-visible:outline-2 focus-visible:outline-accent"
          >
            MCP servers
          </button>
          {mcpOpen ? (
            <McpServerPicker
              connections={[]}
              harness="supercode"
              claudeStatus={new Map()}
              loading={false}
              error=""
              supercodeServers={[
                { name: "docs", scope: "global", status: { status: "connected" } },
                { name: "issues", scope: "project", status: { status: "needs_auth", error: "private" } },
                { name: "archive", scope: "project", status: { status: "disabled" } },
              ]}
              onPick={() => {}}
              onRefresh={() => {}}
              onManage={() => setMcpOpen(false)}
              onDismiss={() => setMcpOpen(false)}
            />
          ) : null}
        </div>
      </div>
    </main>
  )
}

createRoot(document.getElementById("root")!).render(
  <StrictMode>
    <Fixture />
  </StrictMode>,
)
