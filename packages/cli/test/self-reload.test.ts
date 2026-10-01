import { expect, test } from "bun:test"
import { Env } from "../src/env"
import {
  SELF_RELOAD_EXIT_CODE,
  SELF_RELOAD_STATE,
  installedExecutable,
  requestInstalledRelaunch,
  watchExecutableReplacement,
} from "../src/self-reload"

test("source invocations are excluded without resolving an executable", async () => {
  let resolved = false
  const executable = await installedExecutable({
    standalone: false,
    command: ["bun", "src/index.ts"],
    executable: "/runtime/bun",
    canonicalize: async () => {
      resolved = true
      return "/runtime/bun"
    },
  })
  expect(executable).toBeUndefined()
  expect(resolved).toBe(false)
})

test("direct standalone invocations are excluded without the installed launcher", async () => {
  const executable = await installedExecutable({
    standalone: true,
    command: ["/install/supercode"],
    executable: "/install/supercode",
    environment: {},
  })
  expect(executable).toBeUndefined()
})

test("installed identity consumes launcher handoff state", async () => {
  const state = {
    intent: { type: "session", sessionID: "ses_reload" },
    startup: { routeConsumed: true, promptConsumed: false, promptID: "msg_reload" },
  } as const
  const executable = await installedExecutable({
    standalone: true,
    command: ["/install/supercode"],
    executable: "/install/supercode",
    environment: { [SELF_RELOAD_STATE]: "/tmp/reload-state" },
    canonicalize: async () => "/real/supercode",
    fingerprint: async () => "generation-a",
    consumeHandoff: async () => ({ fingerprint: "generation-a", state }),
  })
  expect(executable).toEqual({
    path: "/real/supercode",
    stateFile: "/tmp/reload-state",
    fingerprint: "generation-a",
    handoff: { fingerprint: "generation-a", state },
  })
})

test("reload metadata is excluded from session environments", () => {
  expect(
    Env.session({
      KEEP: "yes",
      SUPERCODE_PASSWORD: "secret",
      [SELF_RELOAD_STATE]: "/tmp/reload-state",
      SUPERCODE_SELF_RELOAD_GENERATION: "old-generation",
      SUPERCODE_ROUTE: '{"type":"home"}',
      SUPERCODE_FAST_BOOT: "1",
    }),
  ).toEqual({ KEEP: "yes" })
})

test("unchanged executable observations do not trigger replacement", async () => {
  const harness = monitorHarness()
  harness.notify()
  await harness.flush()
  expect(harness.monitor.signal.aborted).toBe(false)
  harness.monitor.close()
})

test("replacement events debounce and emit only once", async () => {
  const harness = monitorHarness()
  harness.fingerprint.value = "generation-b"
  harness.notify()
  const first = harness.pending()
  harness.notify()
  const second = harness.pending()
  expect(first.cancelled).toBe(true)
  await harness.run(second)
  expect(await harness.monitor.replacement).toEqual({
    path: "/real/supercode",
    stateFile: "/tmp/reload-state",
    fingerprint: "generation-b",
    handoff: undefined,
  })
  expect(harness.monitor.signal.aborted).toBe(true)
  harness.notify()
  expect(harness.scheduled).toHaveLength(2)
})

test("relaunch persists one-shot state and asks the launcher to restart", async () => {
  const writes: unknown[] = []
  const state = {
    intent: { type: "session", sessionID: "ses_reload" },
    startup: { routeConsumed: true, promptConsumed: false, promptID: "msg_reload" },
  } as const
  const code = await requestInstalledRelaunch(
    {
      path: "/real/supercode",
      stateFile: "/tmp/reload-state",
      fingerprint: "generation-b",
    },
    state,
    async (file, handoff) => {
      writes.push({ file, handoff })
    },
  )
  expect(code).toBe(SELF_RELOAD_EXIT_CODE)
  expect(writes).toEqual([
    {
      file: "/tmp/reload-state",
      handoff: { fingerprint: "generation-b", state },
    },
  ])
})

function monitorHarness() {
  const fingerprint = { value: "generation-a" }
  const scheduled: Array<{ run: () => void; cancelled: boolean }> = []
  let notify = () => {}
  const monitor = watchExecutableReplacement(
    { path: "/real/supercode", stateFile: "/tmp/reload-state", fingerprint: "generation-a" },
    {
      observe: async () => fingerprint.value,
      subscribe: (next) => {
        notify = next
        return () => {}
      },
      schedule: (run) => {
        const timer = { run, cancelled: false }
        scheduled.push(timer)
        return timer
      },
      cancel: (timer) => {
        ;(timer as (typeof scheduled)[number]).cancelled = true
      },
    },
  )
  const run = async (timer: (typeof scheduled)[number]) => {
    if (!timer.cancelled) timer.run()
    await Promise.resolve()
    await Promise.resolve()
  }
  return {
    fingerprint,
    monitor,
    notify: () => notify(),
    scheduled,
    pending: () => scheduled.at(-1)!,
    run,
    flush: () => run(scheduled.at(-1)!),
  }
}
