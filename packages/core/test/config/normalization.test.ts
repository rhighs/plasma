import { describe, expect, test } from "bun:test"
import { Duration, Schema } from "effect"
import { FastCheck } from "effect/testing"
import { ConfigNormalize } from "@supercode/core/config/normalize"
import { HarnessConfig } from "@supercode/core/harness/config"
import { AbsolutePath } from "@supercode/core/schema"
import { Document, Info } from "@supercode/schema/config"
import { Harness } from "@supercode/schema/harness"

const options = { errors: "all", onExcessProperty: "ignore", propertyOrder: "original" } as const

function normalized(input: unknown) {
  const result = ConfigNormalize.normalize(input)
  expect(result.type).toBe("normalized")
  if (result.type !== "normalized") throw new Error("expected normalized config")
  return result
}

function decoded(input: unknown) {
  return Schema.decodeUnknownSync(Info, options)(normalized(input).encoded)
}

function withoutEmptyCompatibilityContainers(input: Record<string, unknown>) {
  const result = structuredClone(input)
  if (typeof result.mcp === "object" && result.mcp !== null && !Array.isArray(result.mcp)) {
    const mcp = result.mcp as Record<string, unknown>
    const originallyEmpty = !Object.keys(mcp).length
    for (const key of ["servers", "timeout"]) {
      if (
        typeof mcp[key] === "object" &&
        mcp[key] !== null &&
        !Array.isArray(mcp[key]) &&
        !Object.keys(mcp[key]).length
      )
        delete mcp[key]
    }
    if (!originallyEmpty && !Object.keys(mcp).length) delete result.mcp
  }
  if (typeof result.compaction === "object" && result.compaction !== null && !Array.isArray(result.compaction)) {
    const compaction = result.compaction as Record<string, unknown>
    const originallyEmpty = !Object.keys(compaction).length
    if (
      typeof compaction.keep === "object" &&
      compaction.keep !== null &&
      !Array.isArray(compaction.keep) &&
      !Object.keys(compaction.keep).length
    )
      delete compaction.keep
    if (!originallyEmpty && !Object.keys(compaction).length) delete result.compaction
  }
  return result
}

describe("ConfigNormalize", () => {
  test("normalizes server-owned harness configuration without credential or environment values", () => {
    const secret = "do-not-store-this-harness-secret"
    const result = normalized({
      harness: {
        enabled: true,
        default: "codex",
        credentials: secret,
        providers: {
          codex: {
            executable: "/opt/supercode/bin/codex",
            profile: "work",
            environment: { TOKEN: secret },
          },
          claude: { enabled: false },
        },
      },
    })

    expect(result.encoded.harness).toEqual({
      enabled: true,
      default: "codex",
      providers: {
        codex: { executable: "/opt/supercode/bin/codex", profile: "work" },
        claude: { enabled: false },
      },
    })
    expect(JSON.stringify(result.encoded)).not.toContain(secret)
    expect(decoded(result.encoded).harness).toMatchObject(result.encoded.harness as object)
  })

  test("resolves harness launch settings by document precedence without exposing or mutating them", () => {
    const global = new Document({
      type: "document",
      path: AbsolutePath.make("/server/config/supercode.jsonc"),
      info: new Info({
        harness: {
          enabled: true,
          default: "codex",
          providers: {
            codex: { executable: "/opt/supercode/bin/codex", profile: "/profiles/global" },
            claude: { executable: "/opt/supercode/bin/claude" },
          },
        },
      }),
    })
    const project = new Document({
      type: "document",
      path: AbsolutePath.make("/project/supercode.json"),
      info: new Info({
        harness: {
          default: "claude",
          providers: {
            codex: { executable: "/project/bin/codex", profile: "/profiles/project" },
            claude: { enabled: false },
          },
        },
      }),
    })

    const entries = [global, project]
    const resolved = HarnessConfig.resolve(entries, { serverConfigDirectory: "/server/config" })
    const launch = HarnessConfig.snapshot(resolved, "codex")
    const reloadedEntries = [global]
    const reloaded = HarnessConfig.resolve(reloadedEntries, { serverConfigDirectory: "/server/config" })

    expect(resolved).toEqual({
      enabled: true,
      default: "claude",
      providers: {
        codex: { enabled: true, executable: "/opt/supercode/bin/codex", profile: "/profiles/global" },
        claude: { enabled: false, executable: "/opt/supercode/bin/claude" },
      },
    })
    expect(JSON.stringify(resolved)).not.toContain("/project/")
    expect(launch).toEqual({
      provider: "codex",
      enabled: true,
      configurationRevision: expect.stringMatching(/^hcfg_[a-f0-9]{32}$/),
      executable: "/opt/supercode/bin/codex",
      environment: { CODEX_HOME: "/profiles/global" },
    })
    if (!launch) throw new Error("expected eligible launch settings")
    expect(Object.isFrozen(launch)).toBe(true)
    expect(Object.isFrozen(launch.environment)).toBe(true)
    const reloadedLaunch = HarnessConfig.snapshot(reloaded, "codex")
    expect(reloadedLaunch).toEqual({
      provider: "codex",
      enabled: true,
      configurationRevision: expect.stringMatching(/^hcfg_[a-f0-9]{32}$/),
      executable: "/opt/supercode/bin/codex",
      environment: { CODEX_HOME: "/profiles/global" },
    })
    expect(HarnessConfig.snapshot(resolved, "codex")?.configurationRevision).toBe(launch.configurationRevision)
    expect(reloadedLaunch?.configurationRevision).not.toBe(launch.configurationRevision)
    expect(HarnessConfig.snapshot(resolved, "claude")).toBeUndefined()
    expect(HarnessConfig.redact(global.info.harness)).toEqual({
      enabled: true,
      default: "codex",
      providers: { codex: {}, claude: {} },
    })
    const evidence = HarnessConfig.launchEvidence(
      launch,
      Harness.Readiness.make({
        state: "ready",
        protocol: "codex-app-server",
        evidence: { version: "1.2.3", authentication: "not-preflighted", capabilities: [] },
      }),
    )
    expect(evidence?.configuration.revision).toBe(launch.configurationRevision)
    expect(JSON.stringify(evidence)).not.toContain("/profiles/project")
    expect(JSON.stringify(evidence)).not.toContain("/opt/supercode/bin/codex")
  })

  test("keeps malformed profile references server-local and unavailable instead of resolving them from a project", () => {
    const resolved = HarnessConfig.resolve(
      [
        new Document({
          type: "document",
          path: AbsolutePath.make("/server/config/supercode.jsonc"),
          info: new Info({
            harness: {
              enabled: true,
              providers: { codex: { profile: "operator-work" }, claude: { profile: " ~/claude" } },
            },
          }),
        }),
      ],
      { serverConfigDirectory: "/server/config" },
    )

    expect(HarnessConfig.snapshot(resolved, "codex")).toBeUndefined()
    expect(HarnessConfig.snapshot(resolved, "claude")).toBeUndefined()
    expect(HarnessConfig.profileEnvironment("codex", "/profiles/codex")).toEqual({ CODEX_HOME: "/profiles/codex" })
    expect(HarnessConfig.profileEnvironment("claude", "/profiles/claude")).toEqual({
      CLAUDE_CONFIG_DIR: "/profiles/claude",
    })
    expect(HarnessConfig.profileEnvironment("codex", "operator-work")).toBeUndefined()
  })

  test("ignores the removed permission_mode key", () => {
    const result = normalized({ permission_mode: "ask", shell: "bash" })
    expect(result.diagnostics).toEqual([])
    expect(result.encoded).toEqual({ shell: "bash" })
    expect(decoded({ permission_mode: "auto" })).not.toHaveProperty("permission_mode")
  })

  test("rejects every non-object root with one root diagnostic", () => {
    for (const input of [null, [], "config", true, 1]) {
      expect(ConfigNormalize.normalize(input)).toEqual({
        type: "rejected",
        diagnostics: [
          {
            kind: "invalid",
            path: ["$"],
            message: "rejected configuration because its root is not an object",
          },
        ],
      })
    }
  })

  test("keeps unrelated native fields when a legacy field is present", () => {
    const result = decoded({ snapshot: false, agents: { reviewer: { system: "Use V2" } } })
    expect(result.snapshots).toBe(false)
    expect(result.agents?.reviewer?.system).toBe("Use V2")
  })

  test("canonicalizes transformed native values through decode then encode", () => {
    const result = normalized({ warming: { interval: "4 minutes", duration: "30 minutes" } })
    expect(result.encoded.warming).toEqual({ interval: "240000 millis", duration: "1800000 millis" })
    const info = Schema.decodeUnknownSync(Info)(result.encoded)
    if (typeof info.warming === "boolean" || info.warming === undefined) throw new Error("expected warming info")
    expect(Duration.toMillis(info.warming.interval ?? Duration.zero)).toBe(240_000)
    expect(Duration.toMillis(info.warming.duration ?? Duration.zero)).toBe(1_800_000)
  })

  test("preserves arbitrary JSON-round-tripped native configuration", () => {
    FastCheck.assert(
      FastCheck.property(Schema.toArbitrary(Info)(FastCheck), (info) => {
        const source = JSON.parse(JSON.stringify(Schema.encodeSync(Info)(info)))
        const result = normalized(source)
        expect(Schema.decodeUnknownSync(Info)(result.encoded)).toEqual(
          Schema.decodeUnknownSync(Info)(withoutEmptyCompatibilityContainers(source)),
        )
      }),
      { numRuns: 100 },
    )
  })

  test("merges named maps by entry and gives valid native entries precedence", () => {
    const result = normalized({
      reference: { legacy: { path: "../legacy" }, duplicate: { path: "../old" } },
      references: { native: { path: "../native" }, duplicate: { path: "../new" } },
      command: { legacy: { template: "legacy" }, duplicate: { template: "old" } },
      commands: { native: { template: "native" }, duplicate: { template: "new" } },
    })
    expect(result.encoded.references).toEqual({
      legacy: { path: "../legacy" },
      native: { path: "../native" },
      duplicate: { path: "../new" },
    })
    expect(result.encoded.commands).toEqual({
      legacy: { template: "legacy" },
      native: { template: "native" },
      duplicate: { template: "new" },
    })
    expect(result.diagnostics.filter((item) => item.kind === "conflict").map((item) => item.path)).toEqual([
      ["references", "duplicate"],
      ["commands", "duplicate"],
    ])
  })

  test("does not report canonical-equal duplicates as conflicts", () => {
    const result = normalized({
      snapshot: false,
      snapshots: false,
      reference: { docs: { path: "../docs" } },
      references: { docs: { path: "../docs" } },
      agent: { reviewer: { prompt: "same" } },
      agents: { reviewer: { system: "same" } },
      provider: { custom: { name: "same" } },
      providers: { custom: { name: "same" } },
      compaction: { preserve_recent_tokens: 1000, keep: { tokens: 1000 } },
    })
    expect(result.diagnostics.filter((item) => item.kind === "conflict")).toEqual([])
  })

  test("uses agent then mode then native agent precedence", () => {
    const result = normalized({
      agent: { reviewer: { prompt: "agent" }, agentOnly: { prompt: "agent-only" } },
      mode: { reviewer: { prompt: "mode" }, modeOnly: { prompt: "mode-only" } },
      agents: { reviewer: { system: "native" }, nativeOnly: { system: "native-only" } },
    })
    expect(result.encoded.agents).toEqual({
      reviewer: { system: "native" },
      agentOnly: { system: "agent-only" },
      modeOnly: { system: "mode-only", mode: "primary" },
      nativeOnly: { system: "native-only" },
    })
    expect(result.diagnostics.filter((item) => item.kind === "conflict").map((item) => item.path)).toEqual([
      ["agents", "reviewer"],
      ["agents", "reviewer"],
    ])
    expect(() => Schema.decodeUnknownSync(Info)(result.encoded)).not.toThrow()
  })

  test("migrates the legacy small model to the title agent", () => {
    const result = normalized({ small_model: "anthropic/claude-haiku-4-5" })
    expect(result.encoded.agents).toEqual({
      title: {
        model: { providerID: "anthropic", model: "claude-haiku-4-5" },
      },
    })
    expect(result.diagnostics).toEqual([])
  })

  test("merges the legacy small model with the title agent", () => {
    const result = normalized({
      small_model: "anthropic/claude-haiku-4-5",
      agent: { title: { prompt: "Custom title prompt" } },
    })
    expect(result.encoded.agents).toEqual({
      title: {
        model: { providerID: "anthropic", model: "claude-haiku-4-5" },
        system: "Custom title prompt",
      },
    })
    expect(result.diagnostics).toEqual([])
  })

  test("omits an invalid legacy small model without exposing its value", () => {
    const secret = "do-not-log-this-value"
    const result = normalized({ small_model: secret })
    expect(result.encoded.agents).toBeUndefined()
    expect(result.diagnostics.map((item) => [item.kind, item.path])).toEqual([["unsupported", ["small_model"]]])
    expect(JSON.stringify(result.diagnostics)).not.toContain(secret)
  })

  test("recovers malformed named entries and retains a valid legacy collision", () => {
    const result = normalized({
      command: { fallback: { template: "legacy" } },
      commands: {
        fallback: { template: 1 },
        valid: { template: "native" },
        invalid: { template: false },
      },
      providers: {
        valid: { name: "Valid" },
        invalid: { env: [1] },
      },
    })
    expect(result.encoded.commands).toEqual({ fallback: { template: "legacy" }, valid: { template: "native" } })
    expect(result.encoded.providers).toEqual({ valid: { name: "Valid" } })
    expect(result.diagnostics.filter((item) => item.kind === "invalid").map((item) => item.path)).toEqual([
      ["commands", "fallback"],
      ["commands", "invalid"],
      ["providers", "invalid"],
    ])
  })

  test("accepts partial model capabilities without reporting a diagnostic", () => {
    const result = normalized({
      providers: {
        demo: { name: "Demo", models: { demo: { name: "Demo", capabilities: { input: ["text"], output: ["text"] } } } },
      },
    })
    expect(result.diagnostics).toEqual([])
    expect(result.encoded.providers).toEqual({
      demo: { name: "Demo", models: { demo: { name: "Demo", capabilities: { input: ["text"], output: ["text"] } } } },
    })
  })

  test("skips only a malformed model and keeps the rest of its provider", () => {
    const result = normalized({
      providers: {
        local: {
          package: "@supercode/ai/providers/openai-compatible",
          settings: { baseURL: "http://127.0.0.1:1234/v1" },
          models: { good: { name: "Good" }, bad: { limit: { context: "large" } } },
        },
      },
      provider: {
        legacy: {
          npm: "@ai-sdk/openai-compatible",
          options: { baseURL: "http://127.0.0.1:8080/v1" },
          models: { good: { name: "Good" }, bad: { limit: { context: "large" } } },
        },
      },
    })
    expect(result.encoded.providers).toMatchObject({
      local: { settings: { baseURL: "http://127.0.0.1:1234/v1" }, models: { good: { name: "Good" } } },
      legacy: { settings: { baseURL: "http://127.0.0.1:8080/v1" }, models: { good: { name: "Good" } } },
    })
    expect(result.encoded.providers).not.toHaveProperty("local.models.bad")
    expect(result.encoded.providers).not.toHaveProperty("legacy.models.bad")
    expect(result.diagnostics.filter((item) => item.kind === "invalid").map((item) => item.path)).toEqual([
      ["provider", "legacy", "models", "bad"],
      ["providers", "local", "models", "bad"],
    ])
  })

  test("uses a valid retired provider alias when the canonical legacy entry is malformed", () => {
    const result = normalized({
      provider: {
        "azure-cognitive-services": { models: { deployment: {} } },
        azure: { env: [1] },
      },
    })
    expect(result.encoded.providers).toHaveProperty("azure.models.deployment")
    expect(result.diagnostics.filter((item) => item.kind === "invalid").map((item) => item.path)).toContainEqual([
      "provider",
      "azure",
    ])
  })

  test("preserves permission source order and appends native rules", () => {
    expect(
      normalized({
        tools: { bash: true, write: false },
        permission: { read: "allow", custom: { first: "deny", second: "ask" }, task: "allow" },
        permissions: [{ action: "native", resource: "*", effect: "deny" }],
      }).encoded.permissions,
    ).toEqual([
      { action: "shell", resource: "*", effect: "allow" },
      { action: "edit", resource: "*", effect: "deny" },
      { action: "read", resource: "*", effect: "allow" },
      { action: "custom", resource: "first", effect: "deny" },
      { action: "custom", resource: "second", effect: "ask" },
      { action: "subagent", resource: "*", effect: "allow" },
      { action: "native", resource: "*", effect: "deny" },
    ])
  })

  test("redacts permission resource keys from invalid diagnostics", () => {
    const result = normalized({
      permission: { bash: { "curl -H Authorization:Bearer TOPSECRET *": "bogus" } },
    })
    expect(result.diagnostics).toEqual([
      {
        kind: "invalid",
        path: ["permission", "bash", "0"],
        message: "skipped malformed recognized value",
      },
    ])
    expect(JSON.stringify(result.diagnostics)).not.toContain("TOPSECRET")
  })

  test("recovers list items for skills, instructions, and permissions", () => {
    const result = normalized({
      skills: { paths: ["./skills", 1], urls: [false, "https://example.com/skills"] },
      instructions: ["one", 2, "three"],
      permissions: [
        { action: "read", resource: "*", effect: "allow" },
        { action: "read", resource: "*", effect: "invalid" },
      ],
    })
    expect(result.encoded.skills).toEqual(["./skills", "https://example.com/skills"])
    expect(result.encoded.instructions).toEqual(["one", "three"])
    expect(result.encoded.permissions).toEqual([{ action: "read", resource: "*", effect: "allow" }])
    expect(result.diagnostics.filter((item) => item.kind === "invalid")).toHaveLength(4)
  })

  test("omits malformed collection roots instead of synthesizing empty values", () => {
    const result = normalized({
      commands: [],
      providers: "invalid",
      references: false,
      agents: 1,
      permissions: {},
      instructions: {},
    })
    expect(result.encoded).toEqual({})
    expect(result.diagnostics.filter((item) => item.kind === "invalid").map((item) => item.path)).toEqual([
      ["references"],
      ["commands"],
      ["agents"],
      ["providers"],
      ["permissions"],
      ["instructions"],
    ])
  })

  test("omits all-invalid formatter and LSP maps while preserving explicit empty maps", () => {
    const invalid = normalized({
      formatter: { prettier: { command: [1] } },
      lsp: { typescript: { command: [1] } },
    })
    expect(invalid.encoded).not.toHaveProperty("formatter")
    expect(invalid.encoded).not.toHaveProperty("lsp")
    expect(invalid.diagnostics.filter((item) => item.kind === "invalid").map((item) => item.path)).toEqual([
      ["formatter", "prettier"],
      ["lsp", "typescript"],
    ])

    expect(normalized({ formatter: {}, lsp: {} }).encoded).toMatchObject({ formatter: {}, lsp: {} })
  })

  test("combines legacy and native MCP servers and merges timeout leaves", () => {
    const result = normalized({
      experimental: { mcp_timeout: 5000 },
      mcp: {
        legacy: { type: "local", command: ["legacy"] },
        duplicate: { type: "remote", url: "https://legacy.example.com" },
        servers: {
          native: { type: "local", command: ["native"] },
          duplicate: { type: "remote", url: "https://native.example.com" },
          invalid: { type: "local", command: [1] },
        },
        timeout: { startup: 1000, catalog: 6000 },
      },
    })
    expect(result.encoded.mcp).toEqual({
      timeout: { catalog: 6000, execution: 5000, startup: 1000 },
      servers: {
        legacy: { type: "local", command: ["legacy"], disabled: undefined, timeout: undefined },
        duplicate: { type: "remote", url: "https://native.example.com" },
        native: { type: "local", command: ["native"] },
      },
    })
    expect(
      result.diagnostics.some((item) => item.kind === "conflict" && item.path.join(".") === "mcp.servers.duplicate"),
    ).toBe(true)
    expect(
      result.diagnostics.some((item) => item.kind === "conflict" && item.path.join(".") === "mcp.timeout.catalog"),
    ).toBe(true)
    expect(
      result.diagnostics.some((item) => item.kind === "invalid" && item.path.join(".") === "mcp.servers.invalid"),
    ).toBe(true)
  })

  test("uses raw MCP discriminators for reserved server names", () => {
    const result = normalized({
      mcp: {
        servers: { type: "local", command: ["reserved-servers"] },
        timeout: { type: "remote", url: "https://reserved.example.com" },
      },
    })
    expect((result.encoded.mcp as { servers: Record<string, unknown> }).servers).toEqual({
      servers: { type: "local", command: ["reserved-servers"], disabled: undefined, timeout: undefined },
      timeout: { type: "remote", url: "https://reserved.example.com", disabled: undefined, timeout: undefined },
    })

    const enabledOnly = normalized({ mcp: { servers: { enabled: true }, timeout: { enabled: false } } })
    expect(enabledOnly.encoded.mcp).toBeUndefined()
    expect(enabledOnly.diagnostics.map((item) => [item.kind, item.path])).toEqual([
      ["unsupported", ["mcp", "servers"]],
      ["unsupported", ["mcp", "timeout"]],
    ])
  })

  test("keeps MCP servers with a numeric timeout and applies it to startup and discovery", () => {
    const input = {
      mcp: {
        servers: { slow: { type: "local", command: ["slow"], timeout: 60000 } },
        timeout: 45000,
      },
    }
    const result = normalized(input)

    expect(result.encoded.mcp).toEqual({
      timeout: { startup: 45000, catalog: 45000 },
      servers: { slow: { type: "local", command: ["slow"], timeout: { startup: 60000, catalog: 60000 } } },
    })
    expect(result.diagnostics).toEqual([])
    expect(decoded(input).mcp?.servers?.slow?.timeout).toMatchObject({ startup: 60000, catalog: 60000 })
  })

  test("normalizes MCP timeout fields in schema order with per-leaf recovery", () => {
    const result = normalized({ mcp: { timeout: { execution: 3000, startup: "invalid", catalog: 2000 } } })

    expect(result.encoded.mcp).toEqual({ timeout: { catalog: 2000, execution: 3000 } })
    expect(result.diagnostics.map((item) => [item.kind, item.path])).toEqual([
      ["invalid", ["mcp", "timeout", "startup"]],
    ])
    expect(normalized({ mcp: { timeout: {} } }).encoded.mcp).toBeUndefined()

    const unknown = normalized({ mcp: { timeout: { unknown: 1000 } } })
    expect(unknown.encoded.mcp).toBeUndefined()
    expect(unknown.diagnostics.map((item) => [item.kind, item.path])).toEqual([["invalid", ["mcp", "timeout"]]])
  })

  test("merges bounded compaction leaves and omits unsupported leaves", () => {
    const result = normalized({
      compaction: {
        auto: false,
        preserve_recent_tokens: 1000,
        keep: { tokens: 2000 },
        reserved: 3000,
        buffer: 4000,
        tail_turns: 2,
        prune: true,
      },
    })
    expect(result.encoded.compaction).toEqual({ auto: false, keep: { tokens: 2000 }, buffer: 4000 })
    expect(result.diagnostics.map((item) => [item.kind, item.path])).toEqual([
      ["unsupported", ["compaction", "tail_turns"]],
      ["unsupported", ["compaction", "prune"]],
      ["conflict", ["compaction", "keep", "tokens"]],
      ["conflict", ["compaction", "buffer"]],
    ])
  })

  test("distinguishes empty, mixed, and wholly malformed enabled provider lists", () => {
    expect(normalized({ enabled_providers: [] }).encoded.experimental).toEqual({
      policies: [{ action: "provider.use", resource: "*", effect: "deny" }],
    })
    expect(normalized({ enabled_providers: [1, "anthropic", false] }).encoded.experimental).toEqual({
      policies: [
        { action: "provider.use", resource: "*", effect: "deny" },
        { action: "provider.use", resource: "anthropic", effect: "allow" },
      ],
    })
    expect(normalized({ enabled_providers: [1, false] }).encoded.experimental).toBeUndefined()
    expect(normalized({ enabled_providers: "anthropic" }).encoded.experimental).toBeUndefined()
  })

  test("appends native policies after migrated provider policies", () => {
    expect(
      normalized({
        enabled_providers: ["anthropic"],
        disabled_providers: ["openai"],
        experimental: {
          portable_shell_scanner: true,
          subagent_depth: 0,
          policies: [{ action: "provider.use", resource: "custom", effect: "allow" }],
        },
      }).encoded.experimental,
    ).toEqual({
      portable_shell_scanner: true,
      subagent_depth: 0,
      policies: [
        { action: "provider.use", resource: "*", effect: "deny" },
        { action: "provider.use", resource: "anthropic", effect: "allow" },
        { action: "provider.use", resource: "openai", effect: "deny" },
        { action: "provider.use", resource: "custom", effect: "allow" },
      ],
    })
  })

  test("keeps an embedded variant in a legacy agent model", () => {
    const result = normalized({ agent: { reviewer: { model: "openai/gpt-5#high", variant: "low" } } })
    expect(decoded({ agent: { reviewer: { model: "openai/gpt-5#high", variant: "low" } } })).toMatchObject({
      agents: { reviewer: { model: { providerID: "openai", model: "gpt-5", variant: "high" } } },
    })
    expect(result.diagnostics).toEqual([
      {
        kind: "unsupported",
        path: ["agent", "reviewer", "variant"],
        message: "omitted unsupported legacy model variant",
      },
    ])
  })

  test("keeps subagent time limits and rejects negative ones", () => {
    expect(
      decoded({ experimental: { subagent_timeout: 0 }, agents: { reviewer: { timeout: 120_000 } } }),
    ).toMatchObject({ experimental: { subagent_timeout: 0 }, agents: { reviewer: { timeout: 120_000 } } })
    const invalid = normalized({ experimental: { subagent_timeout: -1 } })
    expect(invalid.encoded.experimental).toBeUndefined()
    expect(invalid.diagnostics).toMatchObject([{ kind: "invalid", path: ["experimental", "subagent_timeout"] }])
  })

  test("keeps model tiers", () => {
    const result = normalized({ model_tiers: { fast: "openai/gpt-5-mini", strong: "openai/gpt-5#high" } })
    expect(result.diagnostics).toEqual([])
    expect(result.encoded.model_tiers).toEqual({
      fast: { providerID: "openai", model: "gpt-5-mini" },
      strong: { providerID: "openai", model: "gpt-5", variant: "high" },
    })
  })

  test("reports unsupported legacy settings without including their values", () => {
    const secret = "do-not-log-this-value"
    const result = normalized({
      logLevel: "DEBUG",
      agent: { reviewer: { name: secret, prompt: "review" } },
      provider: {
        custom: {
          id: secret,
          whitelist: ["model"],
          models: {
            model: {
              release_date: secret,
              status: "active",
              interleaved: true,
            },
          },
        },
      },
      experimental: { openTelemetry: true },
    })
    expect(result.diagnostics.filter((item) => item.kind === "unsupported").map((item) => item.path)).toEqual([
      ["logLevel"],
      ["agent", "reviewer", "name"],
      ["provider", "custom", "id"],
      ["provider", "custom", "whitelist"],
      ["provider", "custom", "models", "model", "release_date"],
      ["provider", "custom", "models", "model", "status"],
      ["provider", "custom", "models", "model", "interleaved"],
      ["experimental", "openTelemetry"],
    ])
    expect(JSON.stringify(result.diagnostics)).not.toContain(secret)
  })

  test("diagnoses unsupported legacy model selections without dropping their entries", () => {
    const result = normalized({
      command: {
        invalidModel: { template: "one", model: "invalid" },
        invalidVariant: { template: "two", model: "anthropic/model", variant: "bad#variant" },
        missingModel: { template: "three", variant: "high" },
      },
      agent: { invalid: { prompt: "agent", model: "invalid", variant: "" } },
    })
    expect(Object.keys(result.encoded.commands as Record<string, unknown>)).toEqual([
      "invalidModel",
      "invalidVariant",
      "missingModel",
    ])
    expect(Object.keys(result.encoded.agents as Record<string, unknown>)).toEqual(["invalid"])
    expect(result.diagnostics.filter((item) => item.kind === "unsupported").map((item) => item.path)).toEqual([
      ["command", "invalidModel", "model"],
      ["command", "invalidVariant", "variant"],
      ["command", "missingModel", "variant"],
      ["agent", "invalid", "model"],
      ["agent", "invalid", "variant"],
    ])
  })

  test("invalid legacy provider overlays skip only that provider", () => {
    const result = normalized({
      provider: {
        headers: { options: { headers: { valid: "yes", invalid: 1 } } },
        body: { options: { body: "not-an-object" } },
        valid: { options: { headers: { valid: "yes" }, body: { trace: true } } },
      },
    })
    expect(result.encoded.providers).toEqual({
      valid: { settings: {}, headers: { valid: "yes" }, body: { trace: true } },
    })
    expect(result.diagnostics.filter((item) => item.kind === "invalid").map((item) => item.path)).toEqual([
      ["provider", "headers", "options", "headers"],
      ["provider", "body", "options", "body"],
    ])
  })

  test("preserves explicit false, zero, empty list, and empty map presence", () => {
    const result = normalized({
      snapshot: false,
      autoshare: false,
      references: {},
      commands: {},
      agents: {},
      providers: {},
      instructions: [],
      experimental: { subagent_depth: 0 },
    })
    expect(result.encoded).toMatchObject({
      snapshots: false,
      references: {},
      commands: {},
      agents: {},
      providers: {},
      instructions: [],
      experimental: { subagent_depth: 0 },
    })
    expect(result.encoded.share).toBeUndefined()
  })
})
