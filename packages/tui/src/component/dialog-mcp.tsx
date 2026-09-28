import { createEffect, createMemo, createSignal, Show } from "solid-js"
import { useData } from "../context/data"
import { useClient } from "../context/client"
import { Keymap } from "../context/keymap"
import { pipe, sortBy } from "remeda"
import { DialogSelect } from "../ui/dialog-select"
import { useDialog } from "../ui/dialog"
import { useTheme } from "../context/theme"
import { TextAttributes } from "@opentui/core"
import type { McpServer } from "@supercode/client"
import { useToast } from "../ui/toast"
import { DialogErrorDetails } from "./dialog-error-details"
import { DialogIntegration } from "./dialog-integration"
import { useLocation } from "../context/location"

// A retrying server keeps the failure that caused the retry, so it stays inspectable while restarting.
function statusError(status: McpServer["status"]) {
  if (status.status === "failed" || status.status === "needs_auth" || status.status === "pending") return status.error
  return undefined
}

function Status(props: { status: McpServer["status"] }) {
  if (props.status.status === "pending" && props.status.attempt) {
    return <>Restarting (attempt {props.status.attempt}) …</>
  }
  if (props.status.status === "pending") {
    return <>Starting …</>
  }
  if (props.status.status === "connected") {
    return <span style={{ attributes: TextAttributes.BOLD }}>Ready ✓</span>
  }
  if (props.status.status === "failed") {
    return <>Failed !</>
  }
  if (props.status.status === "needs_auth") {
    return <>Sign in required →</>
  }
  return <>Disabled ○</>
}

const scopes = { global: "Global", project: "Project" } as const

export function DialogMcp(props: { initialServer?: string; details?: boolean } = {}) {
  const data = useData()
  const dialog = useDialog()
  const client = useClient()
  const location = useLocation()
  const toast = useToast()
  const theme = useTheme().surface("dialog")
  const current = () => location.ref ?? data.location.default()
  const servers = createMemo(() =>
    pipe(
      data.location.mcp.server.list(current()) ?? [],
      sortBy(
        (server) => server.scope !== "global",
        (server) => server.name,
      ),
    ),
  )
  const initial = props.initialServer ? servers().find((server) => server.name === props.initialServer) : undefined
  const [focused, setFocused] = createSignal<string | undefined>(props.initialServer)
  const [detail, setDetail] = createSignal<McpServer | undefined>(
    props.details && initial?.status.status === "failed" ? initial : undefined,
  )
  // Label shown while a request for the server is in flight.
  const [loading, setLoading] = createSignal<ReadonlyMap<string, string>>(new Map())

  const statusColor = (status: McpServer["status"]) => {
    if (status.status === "connected") return theme.text.feedback.success.base
    if (status.status === "failed") return theme.text.feedback.error.base
    if (status.status === "needs_auth") return theme.text.feedback.warning.base
    return theme.text.muted
  }

  createEffect(() => {
    if (focused()) return
    const first = servers()[0]
    if (first) setFocused(first.name)
  })

  const options = createMemo(() => {
    const busy = loading()
    return servers().map((server) => {
      const label = busy.get(server.name)
      return {
        value: server.name,
        title: server.name,
        category: server.scope ? scopes[server.scope] : undefined,
        footer: label ?? <Status status={server.status} />,
        footerColor:
          label !== undefined || server.status.status === "pending" ? theme.text.muted : statusColor(server.status),
      }
    })
  })

  const focusedServer = createMemo(() => servers().find((server) => server.name === focused()))

  const toggleTitle = createMemo(() => {
    const status = focusedServer()?.status.status
    if (status === "connected" || status === "pending") return "disable"
    if (status === "failed") return "retry"
    if (status === "needs_auth") return "sign in"
    return "enable"
  })

  const focusedError = createMemo(() => {
    const server = focusedServer()
    // Enter starts sign-in for auth-gated integrations instead of showing the auth reason
    if (server?.status.status === "needs_auth" && server.integrationID) return undefined
    return server ? statusError(server.status) : undefined
  })

  const select = (name: string | undefined) => {
    const server = servers().find((entry) => entry.name === name)
    if (!server) return
    if (server.status.status === "needs_auth" && server.integrationID) {
      dialog.replace(() => <DialogIntegration integrationID={server.integrationID} autoConnect />)
      return
    }
    if (!statusError(server.status)) return
    setDetail(server)
  }

  // Enable and disable apply to this location until the Supercode server restarts; nothing is written to config.
  // The mcp.status.changed event refreshes the list, so no manual sync is needed.
  const request = (name: string, label: string, action: "connect" | "disconnect") => {
    if (loading().has(name)) return
    setLoading((prev) => new Map(prev).set(name, label))
    const input = { server: name, location: { directory: current().directory } }
    const call = action === "disconnect" ? client.api.mcp.disconnect(input) : client.api.mcp.connect(input)
    void call.catch(toast.error).finally(() =>
      setLoading((prev) => {
        const next = new Map(prev)
        next.delete(name)
        return next
      }),
    )
  }

  // Auth-gated servers enter the integration flow; running or starting servers stop; others start.
  const toggle = (name: string) => {
    const server = servers().find((entry) => entry.name === name)
    if (!server) return
    if (server.status.status === "needs_auth" && server.integrationID) {
      select(name)
      return
    }
    if (server.status.status === "connected" || server.status.status === "pending")
      return request(name, "Stopping …", "disconnect")
    request(name, "Starting …", "connect")
  }

  // Restarting a global server restarts the one process every project shares.
  const restartable = (name: unknown) => {
    const status = servers().find((server) => server.name === name)?.status.status
    return status === "connected" || status === "failed" || status === "pending"
  }

  return (
    <box>
      <Show
        when={detail()}
        fallback={
          <DialogSelect
            title="MCP servers"
            options={options()}
            preserveSelection
            onMove={(option) => setFocused(option.value as string)}
            onSelect={(option) => select(option.value as string)}
            actions={[
              {
                title: toggleTitle(),
                command: "dialog.mcp.toggle",
                onTrigger: (option) => {
                  setFocused(option.value as string)
                  toggle(option.value as string)
                },
              },
              {
                title: "restart",
                command: "dialog.mcp.restart",
                disabled: (option) => !restartable(option?.value),
                onTrigger: (option) => {
                  setFocused(option.value as string)
                  request(option.value as string, "Restarting …", "connect")
                },
              },
            ]}
            footer={
              <Show when={focusedError()}>
                <text fg={theme.text.muted}>enter to view error</text>
              </Show>
            }
          />
        }
      >
        {(server) => (
          <DialogErrorDetails
            title={`MCP server: ${server().name}`}
            error={statusError(server().status) ?? "Unknown MCP connection error"}
            context={[
              `Status: ${server().status.status}`,
              ...(server().scope === "global" ? ["Scope: global config, one process shared by every project"] : []),
              ...(server().scope === "project" ? ["Scope: project config"] : []),
              `Configuration: mcp.servers.${server().name}`,
              ...(server().integrationID ? [`Integration: ${server().integrationID}`] : []),
            ].join("\n")}
            onBack={() => {
              setDetail(undefined)
              dialog.setSize("medium")
            }}
          />
        )}
      </Show>
    </box>
  )
}
