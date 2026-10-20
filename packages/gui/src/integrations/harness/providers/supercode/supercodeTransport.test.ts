import { Supercode } from "@supercode/client"
import { describe, expect, it, vi } from "vitest"
import {
  createSupercodeTransport,
  eventsFromHarnessLog,
  eventsFromHarnessSnapshot,
  type SupercodeHarnessDetail,
  type SupercodeHarnessLogEntry,
} from "./supercodeTransport"

const detail: SupercodeHarnessDetail = {
  snapshot: {
    sessionID: "harness_1",
    provider: "codex",
    lifecycle: "ready",
    freshness: "fresh",
    cursor: { sessionID: "harness_1", watermark: 4 },
    interactions: [],
    work: [],
    transcript: [],
  },
  capability: {
    provider: "codex",
    readiness: { state: "ready" },
    lifecycle: "ready",
    freshness: "fresh",
    actions: {
      submit: true,
      interrupt: true,
      respond: true,
      recover: false,
      retry: false,
      newRun: true,
    },
  },
}

describe("supercode harness transport", () => {
  it("uses only the generated harness client for server-owned harness controls", async () => {
    const capability = vi.fn(async () => [detail.capability])
    const config = vi.fn(async () => ({ default: "codex" as const }))
    const create = vi.fn(async () => detail)
    const getDetail = vi.fn(async () => detail)
    const snapshot = vi.fn(async () => detail.snapshot)
    const log = vi.fn(async () => [] as SupercodeHarnessLogEntry[])
    const run = vi.fn(async () => ({
      id: "hrun_1",
      launchID: "hlaunch_1",
      text: "hello",
      dispatch: "admitted" as const,
    }))
    const steer = vi.fn(async () => ({ accepted: true }))
    const interrupt = vi.fn(async () => ({ interrupted: true }))
    const respond = vi.fn(async () => ({
      id: "hint_1",
      runID: "hrun_1",
      kind: "approval" as const,
      prompt: "Continue?",
      status: "settled" as const,
      outcome: "accepted" as const,
    }))
    const recover = vi.fn(async () => detail)
    const info = vi.fn(async () => ({}))
    const client = {
      server: { info },
      harness: {
        capability,
        config,
        create,
        detail: getDetail,
        snapshot,
        log,
        run,
        steer,
        interrupt,
        interaction: { respond },
        recover,
      },
    } as unknown as ReturnType<typeof Supercode.make>
    const transport = createSupercodeTransport({
      resolveEndpoint: async () => ({ url: "http://127.0.0.1:4096", password: "server-password" }),
      makeClient: () => client,
    })

    await expect(transport.connect()).resolves.toBe("connected")
    await expect(transport.harnessCapabilities("/repo")).resolves.toEqual([detail.capability])
    await expect(transport.harnessConfig("/repo")).resolves.toEqual({ default: "codex" })
    await expect(
      transport.createHarnessSession({ provider: "codex", title: "Harness", directory: "/repo" }),
    ).resolves.toEqual(detail)
    await expect(transport.harnessDetail("harness_1")).resolves.toEqual(detail)
    await expect(transport.harnessSnapshot("harness_1")).resolves.toEqual(detail.snapshot)
    await expect(transport.harnessLog({ sessionID: "harness_1", after: 4, limit: 10 })).resolves.toEqual([])
    await expect(transport.runHarness({ sessionID: "harness_1", text: "hello" })).resolves.toMatchObject({
      id: "hrun_1",
    })
    await expect(transport.steerHarness({ sessionID: "harness_1", text: "wait" })).resolves.toEqual({ accepted: true })
    await expect(transport.interruptHarness("harness_1")).resolves.toEqual({ interrupted: true })
    await expect(
      transport.respondHarnessInteraction({
        sessionID: "harness_1",
        interactionID: "hint_1",
        outcome: "accepted",
      }),
    ).resolves.toMatchObject({ id: "hint_1" })
    await expect(transport.recoverHarnessSession("harness_1")).resolves.toEqual(detail)

    expect(info).toHaveBeenCalledOnce()
    expect(capability).toHaveBeenCalledWith({ location: { directory: "/repo" } })
    expect(config).toHaveBeenCalledWith({ location: { directory: "/repo" } })
    expect(create).toHaveBeenCalledWith({ provider: "codex", title: "Harness", location: { directory: "/repo" } })
    expect(run).toHaveBeenCalledWith({ sessionID: "harness_1", text: "hello" })
    expect(respond).toHaveBeenCalledWith({
      sessionID: "harness_1",
      interactionID: "hint_1",
      outcome: "accepted",
    })
  })

  it("finds only server-owned harness sessions through session.list before hydrating each one", async () => {
    const list = vi
      .fn()
      .mockResolvedValueOnce({
        data: [
          {
            id: "native_1",
            executionKind: "native",
            projectID: "project_1",
            cost: 0,
            tokens: { input: 0, output: 0, reasoning: 0, cache: { read: 0, write: 0 } },
            time: { created: 0, updated: 0 },
            location: { directory: "/repo" },
          },
          {
            id: "harness_1",
            executionKind: "harness",
            harness: { provider: "codex" },
            projectID: "project_1",
            title: "Codex work",
            cost: 0,
            tokens: { input: 0, output: 0, reasoning: 0, cache: { read: 0, write: 0 } },
            time: { created: 0, updated: 0 },
            location: { directory: "/repo" },
          },
          {
            id: "harness_stale",
            executionKind: "harness",
            harness: { provider: "codex" },
            projectID: "project_1",
            cost: 0,
            tokens: { input: 0, output: 0, reasoning: 0, cache: { read: 0, write: 0 } },
            time: { created: 0, updated: 0 },
            location: { directory: "/repo" },
          },
        ],
        cursor: { next: "page_2" },
      })
      .mockResolvedValueOnce({
        data: [
          {
            id: "harness_2",
            executionKind: "harness",
            harness: { provider: "claude" },
            projectID: "project_1",
            cost: 0,
            tokens: { input: 0, output: 0, reasoning: 0, cache: { read: 0, write: 0 } },
            time: { created: 0, updated: 0 },
            location: { directory: "/repo" },
          },
        ],
        cursor: {},
      })
    const getDetail = vi.fn(async ({ sessionID }: { sessionID: string }) => {
      if (sessionID === "harness_stale") throw new Error("session was removed")
      return detail
    })
    const client = {
      server: { info: vi.fn(async () => ({})) },
      session: { list },
      harness: { detail: getDetail },
    } as unknown as ReturnType<typeof Supercode.make>
    const transport = createSupercodeTransport({
      resolveEndpoint: async () => ({ url: "http://127.0.0.1:4096", password: "server-password" }),
      makeClient: () => client,
    })

    await expect(transport.listHarnessSessions({ directory: "/repo", limit: 2 })).resolves.toEqual({
      sessionIDs: ["harness_1", "harness_stale", "harness_2"],
      sessions: [
        expect.objectContaining({ id: "harness_1", provider: "codex", directory: "/repo", detail }),
        expect.objectContaining({ id: "harness_2", provider: "claude", directory: "/repo", detail }),
      ],
    })
    expect(list).toHaveBeenNthCalledWith(1, { directory: "/repo", limit: 2, order: "desc" })
    expect(list).toHaveBeenNthCalledWith(2, { cursor: "page_2", limit: 2, order: "desc" })
    expect(getDetail).toHaveBeenCalledTimes(3)
    expect(getDetail).toHaveBeenCalledWith({ sessionID: "harness_1" })
    expect(getDetail).toHaveBeenCalledWith({ sessionID: "harness_2" })
  })

  it("retains a discovery detail until its snapshot watermark has a replay delta", async () => {
    const session = {
      id: "harness_1",
      executionKind: "harness" as const,
      harness: { provider: "codex" as const },
      projectID: "project_1",
      cost: 0,
      tokens: { input: 0, output: 0, reasoning: 0, cache: { read: 0, write: 0 } },
      time: { created: 0, updated: 0 },
      location: { directory: "/repo" },
    }
    const refreshed: SupercodeHarnessDetail = {
      ...detail,
      snapshot: {
        ...detail.snapshot,
        cursor: { sessionID: "harness_1", watermark: 5 },
      },
    }
    const list = vi.fn(async () => ({ data: [session], cursor: {} }))
    const getDetail = vi.fn().mockResolvedValueOnce(detail).mockResolvedValueOnce(refreshed)
    const log = vi
      .fn()
      .mockResolvedValueOnce([])
      .mockResolvedValueOnce([
        {
          seq: 5,
          eventID: "event_5",
          event: {
            type: "harness.run.terminalized" as const,
            data: { sessionID: "harness_1", runID: "hrun_1", status: "succeeded" as const },
          },
          created: 0,
        },
      ] satisfies SupercodeHarnessLogEntry[])
    const client = {
      server: { info: vi.fn(async () => ({})) },
      session: { list },
      harness: { detail: getDetail, log },
    } as unknown as ReturnType<typeof Supercode.make>
    const transport = createSupercodeTransport({
      resolveEndpoint: async () => ({ url: "http://127.0.0.1:4096", password: "server-password" }),
      makeClient: () => client,
    })

    const first = await transport.listHarnessSessions()
    const retained = await transport.listHarnessSessions()
    const updated = await transport.listHarnessSessions()

    expect(getDetail).toHaveBeenCalledTimes(2)
    expect(log).toHaveBeenNthCalledWith(1, { sessionID: "harness_1", after: 4, limit: 1 })
    expect(log).toHaveBeenNthCalledWith(2, { sessionID: "harness_1", after: 4, limit: 1 })
    expect(first.sessions[0]?.detail).toBe(detail)
    expect(retained.sessions[0]?.detail).toBe(detail)
    expect(updated.sessions[0]?.detail).toBe(refreshed)
  })

  it("rejects unavailable discovery instead of presenting an authoritative empty result", async () => {
    const transport = createSupercodeTransport({
      resolveEndpoint: async () => ({ url: "http://127.0.0.1:4096", password: "server-password" }),
      makeClient: () =>
        ({
          server: {
            info: async () => {
              throw new Error("connection refused")
            },
          },
        }) as unknown as ReturnType<typeof Supercode.make>,
    })

    await expect(transport.listHarnessSessions()).rejects.toThrow("connection refused")
    expect(transport.status()).toBe("unavailable")
  })

  it("deletes a server session through the generated generic session endpoint", async () => {
    const remove = vi.fn(async () => undefined)
    const client = {
      session: { remove },
    } as unknown as ReturnType<typeof Supercode.make>
    const transport = createSupercodeTransport({
      resolveEndpoint: async () => ({ url: "http://127.0.0.1:4096", password: "server-password" }),
      makeClient: () => client,
    })

    await transport.deleteSession("harness_1")

    expect(remove).toHaveBeenCalledWith({ sessionID: "harness_1" })
  })

  it("hydrates a snapshot, then reads only facts after its watermark", async () => {
    const controller = new AbortController()
    const event: SupercodeHarnessLogEntry = {
      seq: 5,
      eventID: "event_5",
      event: {
        type: "harness.run.terminalized",
        data: { sessionID: "harness_1", runID: "hrun_1", status: "succeeded" },
      },
      created: 0,
    }
    const log = vi.fn(async () => [event])
    const client = {
      server: { info: async () => ({}) },
      harness: {
        snapshot: async () => detail.snapshot,
        log,
      },
    } as unknown as ReturnType<typeof Supercode.make>
    const transport = createSupercodeTransport({
      resolveEndpoint: async () => ({ url: "http://127.0.0.1:4096", password: "server-password" }),
      makeClient: () => client,
      pollIntervalMs: 0,
    })
    const snapshots: SupercodeHarnessDetail["snapshot"][] = []
    const events: SupercodeHarnessLogEntry[] = []

    await transport.followHarness({
      sessionID: "harness_1",
      signal: controller.signal,
      onSnapshot: (next) => snapshots.push(next),
      onEvent: (next) => {
        events.push(next)
        controller.abort()
      },
    })

    expect(snapshots).toEqual([detail.snapshot])
    expect(events).toEqual([event])
    expect(log).toHaveBeenCalledWith(
      { sessionID: "harness_1", after: 4, limit: 100 },
      expect.objectContaining({ signal: expect.any(AbortSignal) }),
    )
  })

  it("retries a failed reconciliation until a terminal replacement snapshot arrives", async () => {
    const controller = new AbortController()
    const terminal = {
      ...detail.snapshot,
      run: {
        id: "hrun_1",
        launchID: "hlaunch_1",
        text: "hello",
        dispatch: "acknowledged" as const,
        status: "succeeded" as const,
      },
    }
    const snapshot = vi
      .fn()
      .mockResolvedValueOnce(detail.snapshot)
      .mockRejectedValueOnce(new Error("snapshot reconciliation failed"))
      .mockResolvedValueOnce(terminal)
    const log = vi.fn().mockRejectedValueOnce(new Error("log gap"))
    const client = {
      server: { info: async () => ({}) },
      harness: { snapshot, log },
    } as unknown as ReturnType<typeof Supercode.make>
    const transport = createSupercodeTransport({
      resolveEndpoint: async () => ({ url: "http://127.0.0.1:4096", password: "server-password" }),
      makeClient: () => client,
      pollIntervalMs: 0,
    })
    const snapshots: SupercodeHarnessDetail["snapshot"][] = []
    const reconciliationErrors = vi.fn()

    await expect(
      transport.followHarness({
        sessionID: "harness_1",
        signal: controller.signal,
        onSnapshot: (next) => {
          snapshots.push(next)
          if (next.run?.status) controller.abort()
        },
        onEvent: () => undefined,
        onReconciliationError: reconciliationErrors,
      }),
    ).resolves.toBeUndefined()

    expect(snapshot).toHaveBeenCalledTimes(3)
    expect(snapshots).toEqual([detail.snapshot, terminal])
    expect(reconciliationErrors).toHaveBeenCalledTimes(2)
  })

  it("surfaces stale replay states through harness status events", () => {
    expect(eventsFromHarnessSnapshot({ ...detail.snapshot, freshness: "stale-reconciling" })).toContainEqual({
      type: "status",
      key: "harness.replay",
      text: "Harness activity is stale; reconciling.",
    })
    expect(eventsFromHarnessSnapshot({ ...detail.snapshot, freshness: "replay-failed" })).toContainEqual({
      type: "status",
      key: "harness.replay",
      text: "Harness activity replay failed; recovery is required.",
    })
  })

  it("treats a legacy raw-response settlement without a public outcome as cancelled", () => {
    const legacy = {
      seq: 5,
      eventID: "event_5",
      event: {
        type: "harness.interaction.settled",
        data: {
          sessionID: "harness_1",
          interactionID: "hint_legacy",
          // Old durable rows could contain response text. The server removes it
          // before replay; the GUI must not turn the resulting absent outcome
          // into a false denial.
          response: "legacy private answer",
        },
      },
      created: 0,
    } as unknown as SupercodeHarnessLogEntry

    expect(eventsFromHarnessLog(legacy)).toEqual([
      { type: "harness.interaction.resolved", interactionID: "hint_legacy", decision: "cancelled" },
    ])
  })

  it("clears a settled legacy interaction without a public outcome from a replacement snapshot", () => {
    expect(
      eventsFromHarnessSnapshot({
        ...detail.snapshot,
        interactions: [
          {
            id: "hint_legacy",
            runID: "hrun_1",
            kind: "approval",
            prompt: "Continue?",
            status: "settled",
          },
        ],
      }),
    ).toContainEqual({
      type: "harness.interaction.resolved",
      interactionID: "hint_legacy",
      decision: "cancelled",
    })
  })
})
