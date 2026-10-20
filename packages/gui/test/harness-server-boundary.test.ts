import { readdir, readFile } from "node:fs/promises"
import { join, relative } from "node:path"
import { fileURLToPath } from "node:url"
import { describe, expect, it } from "vitest"

const packageDirectory = join(fileURLToPath(new URL(".", import.meta.url)), "..")
const frontendDirectory = join(packageDirectory, "src")
const desktopDirectory = join(packageDirectory, "src-tauri", "src")

type SourceFile = {
  path: string
  contents: string
}

type BoundaryRule = {
  name: string
  pattern: RegExp
}

const ignoredDirectories = new Set(["node_modules", "dist", "build", "coverage", "target", ".git"])

/**
 * Codex and Claude Code are server-owned harnesses. The desktop may present
 * their transcripts and call the public Supercode client, but it must never
 * regain a second process, protocol, account, or configuration owner.
 *
 * This is deliberately a structural check, not a ban on provider names. Old
 * records, labels, fixtures, and explanatory copy may still say "Codex" or
 * "Claude"; only code that grants the desktop provider authority is rejected.
 */
describe("server-native harness boundary", () => {
  it("scans both source roots and retains the public Supercode bridge", async () => {
    const [frontend, desktop] = await Promise.all([frontendSources(), desktopSources()])

    expect(frontend.length).toBeGreaterThan(100)
    expect(desktop.length).toBeGreaterThan(20)
    expect(frontend.some((file) => file.path === "src/main.tsx")).toBe(true)
    expect(desktop.some((file) => file.path === "src-tauri/src/lib.rs")).toBe(true)

    const transport = sourceAt(frontend, "src/integrations/harness/providers/supercode/supercodeTransport.ts")
    const bridge = sourceAt(frontend, "src/integrations/harness/core/serverHarness.ts")
    expect(transport.contents).toMatch(/from\s+["']@supercode\/client["']/)
    expect(bridge.contents).toMatch(/createSupercodeHarnessAdapter/)
  })

  it("keeps direct provider adapters and desktop harness commands out of the frontend", async () => {
    const frontend = runtimeSources(await frontendSources())

    expect(
      frontend
        .map((file) => file.path)
        .filter((path) =>
          [
            "src/integrations/harness/providers/claude/",
            "src/integrations/harness/providers/codex/",
            "src/integrations/harness/core/child.ts",
            "src/integrations/harness/core/availability.ts",
            "src/integrations/harness/core/availabilityState.ts",
            "src/integrations/harness/core/auth.ts",
            "src/integrations/harness/core/authSupport.ts",
            "src/integrations/harness/core/jsonRpc.ts",
            "src/integrations/harness/core/acp.ts",
            "src/integrations/harness/core/acpSubagents.ts",
          ].some((retired) => path === retired || path.startsWith(retired)),
        ),
    ).toEqual([])

    expect(matches(frontend, frontendRules)).toEqual([])
    expect(providerNetworkMatches(frontend)).toEqual([])
    expect(matches(frontend, retiredAppFrontendRules)).toEqual([])
    expect(
      frontend
        .map((file) => file.path)
        .filter((path) =>
          [
            "src/features/agent-app/",
            "src/features/assistants/model/assistantConversation.ts",
            "src/features/assistants/model/assistantSessionCompletion.ts",
          ].some((retired) => path === retired || path.startsWith(retired)),
        ),
    ).toEqual([])
  })

  it("keeps provider ownership out of the Tauri host", async () => {
    const desktop = runtimeSources(await desktopSources())

    expect(
      desktop
        .map((file) => file.path)
        .filter((path) =>
          [
            "src-tauri/src/harness.rs",
            "src-tauri/src/account_identity.rs",
            "src-tauri/src/codex_assistant_store.rs",
            "src-tauri/src/harness_updates.rs",
            "src-tauri/src/rate_limits.rs",
            "src-tauri/src/mcp.rs",
            "src-tauri/src/control_cli.rs",
          ].includes(path),
        ),
    ).toEqual([])

    expect(matches(desktop, desktopRules)).toEqual([])
    expect(matches(desktop, retiredAppDesktopRules)).toEqual([])
    expect(providerNetworkMatches(desktop)).toEqual([])
  })
})

const frontendRules: BoundaryRule[] = [
  {
    name: "provider-owned Tauri command",
    pattern:
      /\b(?:invoke|tauriInvoke|backend\.invoke)(?:<[^>]*>)?\s*\(\s*["'](?:harness_(?:resolve(?:_(?:codex|claude|configured|opencode))?|runtime_binary_paths|free_port|spawn|write|kill(?:_all)?|http|sse_(?:open|close)|exec|(?:usage|reset|profile|credential|login|logout)(?:_[a-z_]+)?)|(?:claude|codex)_(?:mcp_(?:list|add|remove)|(?:login|logout|account|profile|credential|usage|reset)(?:_[a-z_]+)?)|mcp_provider_login|provider_(?:account_(?:remove|identity|login|logout|set|write|delete|clear|credential[a-z_]*)|(?:login|logout|profile|credential|usage|reset)(?:_[a-z_]+)?)|fetch_claude_usage|codex_assistant_store_[a-z_]+|claude_shell_commands|mcp_(?:list|add|remove|discover|update))["']/,
  },
  {
    name: "direct provider subprocess launcher",
    pattern: /\b(?:Command\.(?:create|sidecar)|Bun\.spawn|spawn)\s*\(\s*["'](?:claude|codex)(?:\s|["'])/,
  },
  {
    name: "direct provider binary resolution",
    pattern:
      /\b(?:resolve(?:Executable|Binary|Command)|find(?:Executable|Binary)|which)\s*\(\s*["'](?:claude|codex)["']\s*\)/,
  },
  {
    name: "direct provider SDK import",
    pattern: /(?:from\s*|import\s*\(\s*)["'](?:@anthropic-ai\/sdk|@openai\/codex|@openai\/agents)["']/,
  },
  {
    name: "raw provider profile environment access",
    pattern:
      /\b(?:process|Bun)\.env(?:\?\.|\.)?(?:CODEX_HOME|CLAUDE_CONFIG_DIR)\b|\b(?:process|Bun)\.env\s*\[\s*["'](?:CODEX_HOME|CLAUDE_CONFIG_DIR)["']\s*\]/,
  },
]

const retiredAppFrontendRules: BoundaryRule[] = [
  {
    name: "retired local app-control command",
    pattern: /\b(?:invoke|tauriInvoke|backend\.invoke)(?:<[^>]*>)?\s*\(\s*["'](?:app_cli_path|control_reply)["']/,
  },
  {
    name: "retired child control event",
    pattern: /\b(?:listen|once)\s*\(\s*["']supercode-control-request["']/,
  },
  {
    name: "retired Operator app-access command",
    pattern: /\b(?:OPERATOR_COMMAND|consumeOperatorCommand|operatorEnabledInThread)\b/,
  },
]

const desktopRules: BoundaryRule[] = [
  {
    name: "retired desktop harness host",
    pattern: /\bHarnessHost\b|\bconfigure_child\b|\bmod\s+harness\b|\bcrate::harness\b/,
  },
  {
    name: "provider harness command",
    pattern:
      /\b(?:harness_(?:resolve(?:_(?:codex|claude|configured|opencode))?|runtime_binary_paths|free_port|spawn|write|kill(?:_all)?|http|sse_(?:open|close)|exec|(?:usage|reset|profile|credential|login|logout)(?:_[a-z_]+)?)|(?:claude|codex)_(?:mcp_(?:list|add|remove)|(?:login|logout|account|profile|credential|usage|reset)(?:_[a-z_]+)?)|mcp_provider_login|provider_(?:account_(?:remove|identity|login|logout|set|write|delete|clear|credential[a-z_]*)|(?:login|logout|profile|credential|usage|reset)(?:_[a-z_]+)?)|fetch_claude_usage|codex_assistant_store_[a-z_]+|claude_shell_commands|mcp_(?:list|add|remove|discover|update))\b/,
  },
  {
    name: "direct provider process launcher",
    pattern: /\b(?:std::process::)?Command::new\s*\(\s*"(?:claude|codex)"\s*\)/,
  },
  {
    name: "direct provider binary resolution",
    pattern: /\bresolve_gui_binary\s*\(\s*"(?:claude|codex)"\s*\)/,
  },
  {
    name: "raw provider profile environment access",
    pattern: /\b(?:std::)?env::(?:var|var_os|set_var|remove_var)\s*\(\s*"(?:CODEX_HOME|CLAUDE_CONFIG_DIR)"/,
  },
]

const retiredAppDesktopRules: BoundaryRule[] = [
  {
    name: "retired local app-control bridge",
    pattern: /\b(?:app_cli_path|control_reply|control_cli|SUPERCODE_(?:CONTROL|APP)_\w*|supercode-control-request)\b/,
  },
]

function sourceAt(files: SourceFile[], path: string): SourceFile {
  const file = files.find((file) => file.path === path)
  if (!file) throw new Error(`Expected ${path} to be part of the boundary scan`)
  return file
}

function runtimeSources(files: SourceFile[]): SourceFile[] {
  return files.filter((file) => !/\.(?:test|spec)\.[jt]sx?$/.test(file.path))
}

async function frontendSources() {
  return collectSources(frontendDirectory, /\.(ts|tsx)$/)
}

async function desktopSources() {
  return collectSources(desktopDirectory, /\.rs$/)
}

async function collectSources(directory: string, extension: RegExp): Promise<SourceFile[]> {
  const files: SourceFile[] = []
  await walk(directory, extension, files)
  return files
}

async function walk(directory: string, extension: RegExp, files: SourceFile[]): Promise<void> {
  for (const entry of await readdir(directory, { withFileTypes: true })) {
    if (entry.name.startsWith(".") || ignoredDirectories.has(entry.name)) continue
    const path = join(directory, entry.name)
    if (entry.isDirectory()) {
      await walk(path, extension, files)
      continue
    }
    if (!extension.test(entry.name)) continue
    files.push({
      path: relative(packageDirectory, path).replaceAll("\\", "/"),
      contents: await readFile(path, "utf8"),
    })
  }
}

function matches(files: SourceFile[], rules: BoundaryRule[]) {
  return files.flatMap((file) => {
    const contents = stripCommentsPreservingStrings(file.contents, file.path.endsWith(".rs"))
    return rules.filter((rule) => rule.pattern.test(contents)).map((rule) => `${file.path}: ${rule.name}`)
  })
}

function providerNetworkMatches(files: SourceFile[]) {
  return files
    .filter((file) => {
      const contents = stripCommentsPreservingStrings(file.contents, file.path.endsWith(".rs"))
      return (
        /\b(?:reqwest|ureq)::|\bClient::new\s*\(\)|\.request\s*\(|\.get\s*\(|\.post\s*\(|\bfetch\s*\(|\bEventSource\s*\(|\bWebSocket\s*\(|\baxios\.(?:get|post|put|patch|request)\s*\(/.test(
          contents,
        ) && /https?:\/\/(?:api\.)?(?:openai\.com|anthropic\.com|claude\.ai|chatgpt\.com)\b/.test(contents)
      )
    })
    .map((file) => `${file.path}: direct provider HTTP or SSE transport`)
}

function stripCommentsPreservingStrings(source: string, rust: boolean) {
  let result = ""
  let index = 0
  let quote: "'" | '"' | "`" | undefined

  while (index < source.length) {
    const current = source[index]
    const next = source[index + 1]
    if (quote) {
      result += current
      if (current === "\\") {
        result += next ?? ""
        index += 2
        continue
      }
      if (current === quote) quote = undefined
      index += 1
      continue
    }
    if (current === '"' || current === "`" || (!rust && current === "'")) {
      quote = current
      result += current
      index += 1
      continue
    }
    if (current === "/" && next === "/") {
      index = source.indexOf("\n", index)
      if (index < 0) break
      result += "\n"
      index += 1
      continue
    }
    if (current === "/" && next === "*") {
      const end = source.indexOf("*/", index + 2)
      index = end < 0 ? source.length : end + 2
      continue
    }
    result += current
    index += 1
  }
  return result
}
