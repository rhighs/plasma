import type { RecentProject } from "../../projects/model/recents"

/**
 * The desktop can display MCP facts delivered with a server-owned session,
 * but it must not edit provider configuration or launch provider login flows.
 */
export function McpSettings({ cwd: _cwd, recents: _recents = [] }: { cwd: string; recents?: RecentProject[] }) {
  return (
    <section
      id="setting-mcp-servers"
      data-setting-id="mcp-servers"
      className="rounded-xl border border-content/10 bg-content/[0.03] p-5"
    >
      <h2 className="text-sm font-semibold">MCP connections</h2>
      <p className="mt-2 max-w-xl text-sm leading-6 text-content/55">
        MCP servers are configured and run by the Supercode server. This desktop client does not read, write, sign in
        to, or launch local MCP providers.
      </p>
    </section>
  )
}
