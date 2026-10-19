import { useEffect, useId, useMemo, useRef, useState } from "react"
import { ChevronDown, RefreshCw, Search, Settings } from "../../../shared/ui/icons"
import { useLockOverscroll } from "../../../shared/hooks/useLockOverscroll"
import { HarnessIcon } from "./HarnessIcon"
import { MCP_PROVIDER_LABELS, type McpConnection } from "../../settings/model/mcp"
import { mcpPickerServers, supercodeMcpPickerServers } from "../model/mcpPicker"
import { supercodeMcpDetail, supercodeMcpStatus, type SupercodeMcpServer } from "../../settings/model/supercodeMcp"
import type { HarnessId } from "../model/session"

export function McpServerPicker({
  connections,
  harness,
  claudeStatus,
  loading,
  error,
  supercodeServers = [],
  onRefresh,
  onPick,
  onManage,
  onDismiss,
}: {
  connections: McpConnection[]
  harness: HarnessId
  claudeStatus: ReadonlyMap<string, string>
  loading: boolean
  error: string
  supercodeServers?: SupercodeMcpServer[]
  onRefresh?: () => void
  onPick: (server: McpConnection) => void
  onManage: () => void
  onDismiss: (reason: "escape" | "outside") => void
}) {
  const [query, setQuery] = useState("")
  const [active, setActive] = useState(0)
  const [inspected, setInspected] = useState<string | null>(null)
  const listboxId = `mcp-server-picker-${useId()}`
  const search = useRef<HTMLInputElement>(null)
  const picker = useRef<HTMLDivElement>(null)
  const activeOption = useRef<HTMLButtonElement>(null)
  const lockOverscroll = useLockOverscroll<HTMLDivElement>()
  const servers = useMemo(
    () => (harness === "supercode" ? [] : mcpPickerServers(connections, harness, claudeStatus, query)),
    [connections, harness, claudeStatus, query],
  )
  const visibleSupercode = supercodeMcpPickerServers(supercodeServers, query)
  const selectable =
    harness === "supercode"
      ? visibleSupercode.map((_, index) => index)
      : servers.flatMap((server, index) => (server.availability === "available" ? [index] : []))

  useEffect(() => {
    search.current?.focus()
  }, [])
  useEffect(() => {
    setActive(selectable[0] ?? 0)
  }, [query, connections, harness, claudeStatus, supercodeServers])
  useEffect(() => {
    activeOption.current?.scrollIntoView?.({ block: "nearest" })
  }, [active])
  useEffect(() => {
    const dismissOutside = (event: PointerEvent) => {
      if (event.target instanceof Node && !picker.current?.contains(event.target)) {
        onDismiss("outside")
      }
    }
    document.addEventListener("pointerdown", dismissOutside)
    return () => document.removeEventListener("pointerdown", dismissOutside)
  }, [onDismiss])

  return (
    <div
      ref={picker}
      data-mcp-picker
      role="dialog"
      aria-label={harness === "supercode" ? "Inspect Supercode MCP servers" : "Choose an MCP server"}
      onKeyDown={(event) => {
        if (event.nativeEvent.isComposing) return
        if (event.key === "Escape") {
          event.preventDefault()
          event.stopPropagation()
          onDismiss("escape")
        }
      }}
      className="overflow-hidden rounded-lg border border-content/10 bg-content/5 shadow-xl backdrop-blur-xl"
    >
      <div className="flex items-center gap-2 border-b border-content/10 px-3 py-2">
        <Search className="size-3.5 shrink-0 text-content/45" />
        <input
          ref={search}
          role="combobox"
          aria-controls={listboxId}
          aria-expanded="true"
          aria-activedescendant={selectable.includes(active) ? `${listboxId}-option-${active}` : undefined}
          aria-label="Search MCP servers"
          value={query}
          onChange={(event) => setQuery(event.target.value)}
          onKeyDown={(event) => {
            if (event.nativeEvent.isComposing) return
            if (event.key === "ArrowDown" || event.key === "ArrowUp") {
              event.preventDefault()
              if (selectable.length === 0) return
              const index = selectable.indexOf(active)
              const offset = event.key === "ArrowDown" ? 1 : -1
              setActive(selectable[(index + offset + selectable.length) % selectable.length])
            }
            if (event.key === "Enter") {
              event.preventDefault()
              const server = servers[active]
              if (harness === "supercode") {
                if (visibleSupercode[active]) setInspected(visibleSupercode[active].name)
              } else if (server?.availability === "available") onPick(server)
            }
          }}
          className="min-w-0 flex-1 bg-transparent text-[13px] text-content outline-none placeholder:text-content/40"
          placeholder="Search MCP servers…"
        />
        <button
          type="button"
          aria-label="Close MCP picker"
          title="Back to the conversation (Esc)"
          onClick={() => onDismiss("escape")}
          className="grid size-7 shrink-0 place-items-center rounded-md text-content/45 transition-colors hover:bg-content/8 hover:text-content focus-visible:outline-2 focus-visible:outline-offset-1 focus-visible:outline-accent"
        >
          <ChevronDown className="size-4" strokeWidth={1.75} />
        </button>
      </div>
      <div
        ref={lockOverscroll}
        id={listboxId}
        role="listbox"
        aria-label="MCP servers"
        className="max-h-[min(184px,45vh)] overflow-y-auto overscroll-none p-1"
      >
        {loading ? (
          <p className="px-2 py-2 text-[12px] text-content/50">Checking MCP servers…</p>
        ) : error ? (
          <p role="alert" className="px-2 py-2 text-[12px] text-red-400">
            {error}
          </p>
        ) : harness === "supercode" && visibleSupercode.length === 0 ? (
          <p className="px-2 py-2 text-[12px] text-content/50">
            {query ? "No matching MCP servers" : "No Supercode MCP servers configured here"}
          </p>
        ) : harness === "supercode" ? (
          visibleSupercode.map((server, index) => (
            <button
              key={server.name}
              id={`${listboxId}-option-${index}`}
              ref={active === index ? activeOption : undefined}
              type="button"
              role="option"
              aria-selected={inspected === server.name}
              onFocus={() => setActive(index)}
              onMouseEnter={() => setActive(index)}
              onClick={() => setInspected(server.name)}
              className={`flex min-h-11 w-full items-center gap-2 rounded-md px-2 py-1.5 text-left focus-visible:outline-2 focus-visible:outline-offset-1 focus-visible:outline-accent ${active === index ? "bg-selection text-content" : "text-content hover:bg-content/5"}`}
            >
              <HarnessIcon harness="supercode" className="size-4 shrink-0" />
              <span className="min-w-0 flex-1">
                <span className="block truncate text-[13px]">{server.name}</span>
                <span className="block text-[11px] text-content/45">{server.scope ?? "Scope unknown"}</span>
              </span>
              <span className="text-[11px] text-content/65">{supercodeMcpStatus(server)}</span>
            </button>
          ))
        ) : servers.length === 0 ? (
          <p className="px-2 py-2 text-[12px] text-content/50">
            {query ? "No matching MCP servers" : "No MCP servers found"}
          </p>
        ) : (
          servers.map((server, index) => {
            const available = server.availability === "available"
            return (
              <button
                key={`${server.provider}:${server.scope}:${server.configPath}:${server.name}`}
                id={`${listboxId}-option-${index}`}
                ref={available && active === index ? activeOption : undefined}
                type="button"
                role="option"
                aria-selected={available && active === index}
                aria-disabled={!available}
                disabled={!available}
                onFocus={() => {
                  if (available) setActive(index)
                }}
                onMouseEnter={() => {
                  if (available) setActive(index)
                }}
                onClick={() => onPick(server)}
                className={`flex h-11 w-full items-center gap-2 rounded-md px-2 py-1.5 text-left focus-visible:outline-2 focus-visible:outline-offset-1 focus-visible:outline-accent ${available ? (active === index ? "bg-selection text-content" : "text-content hover:bg-content/5") : "cursor-default text-content/40"}`}
              >
                <HarnessIcon
                  harness={server.provider === "claude_desktop" ? "claude" : server.provider}
                  className="size-4 shrink-0"
                />
                <span className="min-w-0 flex-1">
                  <span className="block truncate text-[13px]">{server.name}</span>
                  <span className="block truncate text-[11px] text-content/45">
                    {MCP_PROVIDER_LABELS[server.provider]} · {server.scope}
                  </span>
                </span>
                <span
                  className={`max-w-[40%] shrink-0 truncate text-[11px] ${server.availability === "authentication" ? "text-amber-400" : "text-content/45"}`}
                >
                  {server.availability === "authentication"
                    ? "Needs authentication"
                    : server.availability === "unavailable"
                      ? server.detail
                      : "Available"}
                </span>
              </button>
            )
          })
        )}
      </div>
      {harness === "supercode" ? (
        <div className="border-t border-content/10 px-3 py-2 text-[11px] leading-relaxed text-content/60">
          {supercodeServers.find((server) => server.name === inspected) ? (
            <section role="region" aria-label={`MCP details for ${inspected}`}>
              {supercodeMcpDetail(supercodeServers.find((server) => server.name === inspected)!)}
              <span className="block">
                Execution machine unknown. Inspecting does not change permissions or availability.
              </span>
            </section>
          ) : (
            "Inspect a server for status. This does not add anything to your message."
          )}
          <button
            type="button"
            onClick={onRefresh}
            disabled={loading}
            className="mt-2 flex items-center gap-1 rounded-md text-content/70 hover:text-content focus-visible:outline-2 focus-visible:outline-accent disabled:opacity-50"
          >
            <RefreshCw className="size-3" /> Refresh status
          </button>
        </div>
      ) : null}
      <button
        type="button"
        onClick={onManage}
        className="flex w-full items-center gap-2 border-t border-content/10 px-3 py-2 text-left text-[12px] text-content/65 hover:bg-content/5 hover:text-content"
      >
        <Settings className="size-3.5" />
        Manage MCP Servers…
      </button>
    </div>
  )
}
