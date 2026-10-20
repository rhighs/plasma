import { expect, test } from "bun:test"
import { Schema } from "effect"
import { HttpApiMiddleware } from "effect/unstable/httpapi"
import {
  HarnessCreatePayload,
  HarnessPublicConfig,
  HarnessResponsePayload,
  makeHarnessGroup,
} from "../src/groups/harness.js"
import { PublicSessionInfo, SessionsResponse } from "../src/groups/session.js"

class SessionLocation extends HttpApiMiddleware.Service<SessionLocation>()("test/HarnessSessionLocation") {}
class Location extends HttpApiMiddleware.Service<Location>()("test/HarnessLocation") {}

test("publishes the complete server-owned harness route surface", () => {
  const group = makeHarnessGroup(Location, SessionLocation)

  expect(
    Object.values(group.endpoints)
      .map((endpoint) => `${endpoint.method} ${endpoint.path}`)
      .sort(),
  ).toEqual([
    "GET /api/harness/:sessionID",
    "GET /api/harness/:sessionID/log",
    "GET /api/harness/:sessionID/snapshot",
    "GET /api/harness/capability",
    "GET /api/harness/config",
    "POST /api/harness",
    "POST /api/harness/:sessionID/interaction/:interactionID/respond",
    "POST /api/harness/:sessionID/interrupt",
    "POST /api/harness/:sessionID/recover",
    "POST /api/harness/:sessionID/run",
    "POST /api/harness/:sessionID/steer",
  ])

  expect(
    (
      [
        "harness.detail",
        "harness.snapshot",
        "harness.log",
        "harness.run",
        "harness.steer",
        "harness.interrupt",
        "harness.interaction.respond",
        "harness.recover",
      ] as const
    ).every((identifier) => group.endpoints[identifier].middlewares.has(SessionLocation)),
  ).toBe(true)
})

test("publishes harness ownership through the regular session discovery shape", () => {
  const session = Schema.decodeUnknownSync(Schema.toEncoded(PublicSessionInfo))({
    id: "ses_harness_discovery",
    executionKind: "harness",
    harness: {
      provider: "codex",
      executable: "C:\\server-only\\codex.exe",
      profile: "operator-profile",
      environment: { SERVER_SECRET: "do-not-leak" },
    },
    projectID: "prj_harness_discovery",
    cost: 0,
    tokens: { input: 0, output: 0, reasoning: 0, cache: { read: 0, write: 0 } },
    time: { created: 0, updated: 0 },
    location: { directory: "C:\\repo" },
  })

  expect(session).toMatchObject({
    executionKind: "harness",
    harness: { provider: "codex" },
  })
  expect(JSON.stringify(session)).not.toContain("server-only")
  expect(JSON.stringify(session)).not.toContain("operator-profile")
  expect(JSON.stringify(session)).not.toContain("SERVER_SECRET")
  expect(Schema.decodeUnknownSync(SessionsResponse)({ data: [session], cursor: {} })).toMatchObject({
    data: [{ id: session.id, executionKind: "harness", harness: { provider: "codex" } }],
  })
})

test("redacts server-local harness launch references from public configuration", () => {
  expect(
    Schema.encodeUnknownSync(HarnessPublicConfig)({
      enabled: true,
      default: "codex",
      executable: "C:\\server-only\\codex.exe",
      profile: "operator-profile",
      environment: { SERVER_SECRET: "do-not-leak" },
      providers: {
        codex: { enabled: true, executable: "C:\\server-only\\codex.exe" },
        claude: { enabled: false, profile: "operator-profile" },
      },
    }),
  ).toEqual({
    enabled: true,
    default: "codex",
    providers: {
      codex: { enabled: true },
      claude: { enabled: false },
    },
  })
})

test("rejects remote workspace placement and raw provider controls", () => {
  expect(() =>
    Schema.decodeUnknownSync(HarnessCreatePayload)({
      provider: "codex",
      location: { directory: "C:\\repo", workspaceID: "workspace_remote" },
    }),
  ).toThrow()

  expect(() =>
    Schema.decodeUnknownSync(HarnessResponsePayload)({
      outcome: "accepted",
      answer: "continue",
      providerControl: { method: "send_raw", params: ["--unsafe"] },
    }),
  ).toThrow()
})
