import { $ } from "bun"
import { describe, expect } from "bun:test"
import path from "path"
import { AIError, LanguageModel, LLMEvent, LLMRequest, TransportError } from "@plasma/ai"
import { OpenAIChat } from "@plasma/ai/protocols"
import { TestLLM } from "@plasma/ai/testing"
import { Deferred, Effect, Fiber, Layer, Option, Stream } from "effect"
import { eq } from "drizzle-orm"
import { Agent } from "@plasma/core/agent"
import { Bus } from "@plasma/core/bus"
import { Database } from "@plasma/core/database/database"
import { AppNodeBuilder } from "@plasma/core/effect/app-node-builder"
import { LayerNodePlatform } from "@plasma/core/effect/app-node-platform"
import { Form } from "@plasma/core/form"
import { Job } from "@plasma/core/job"
import { Location } from "@plasma/core/location"
import { LocationServiceMap } from "@plasma/core/location-service-map"
import { Permission } from "@plasma/core/permission"
import { Plugin } from "@plasma/core/plugin"
import { AbsolutePath } from "@plasma/core/schema"
import { Session } from "@plasma/core/session"
import { SessionEvent } from "@plasma/core/session/event"
import { SessionExecution } from "@plasma/core/session/execution"
import { SessionMessage } from "@plasma/core/session/message"
import { SessionRunnerModel } from "@plasma/core/session/runner/model"
import { SessionSuggestion } from "@plasma/core/session/suggestion"
import { SessionTable } from "@plasma/core/session/sql"
import { Shell } from "@plasma/core/shell"
import { Snapshot } from "@plasma/core/snapshot"
import { Global } from "@plasma/util/global"
import { LayerNode } from "@plasma/util/effect/layer-node"
import { tempGlobalLayer } from "./fixture/global"
import { offlineModels } from "./fixture/models"
import { tmpdirScoped } from "./fixture/tmpdir"
import { testEffect } from "./lib/effect"
import { askFor } from "./lib/permission"

// Real SessionExecution, runner, tools, permissions, forms, jobs, and shell processes. Only the
// provider (TestLLM) and model resolution are substituted, so every interrupt below travels the
// same path as a TUI Esc: Session.interrupt -> SessionExecution -> runner -> step -> tools.
const llm = TestLLM.testLayer()
// The next capture hangs when armed, like a worktree too large to snapshot quickly.
const slowCapture: { next?: Deferred.Deferred<void> } = {}
const it = testEffect(
  AppNodeBuilder.build(
    LayerNode.group([Database.node, Bus.node, Job.node, Session.node, SessionExecution.node, LocationServiceMap.node]),
    [
      Global.node.replace(tempGlobalLayer),
      offlineModels,
      LayerNodePlatform.llmClient.replace(llm),
      Snapshot.node.replace(
        Snapshot.node.mapLayer((layer) =>
          Layer.effect(
            Snapshot.Service,
            Effect.map(Snapshot.Service, (snapshots) =>
              Snapshot.Service.of({
                ...snapshots,
                capture: () =>
                  Effect.suspend(() => {
                    const hang = slowCapture.next
                    if (!hang) return snapshots.capture()
                    slowCapture.next = undefined
                    return Deferred.succeed(hang, undefined).pipe(Effect.andThen(Effect.never))
                  }),
              }),
            ),
          ).pipe(Layer.provide(layer)),
        ),
      ),
      SessionRunnerModel.node.replace(
        Layer.succeed(SessionRunnerModel.Service, {
          resolve: () =>
            Effect.succeed(
              SessionRunnerModel.resolved(
                LanguageModel.make({ id: "interrupt", provider: "test", route: OpenAIChat.route }),
                {
                  capabilities: { tools: true, input: ["text"], output: ["text"] },
                  cost: [],
                  limit: { context: 200_000, output: 32_000 },
                },
              ),
            ),
        }),
      ),
      // Next-prompt suggestions are another best-effort model consumer; the request counts below
      // track the runner's own calls, the same way the fixture title keeps naming calls out.
      SessionSuggestion.node.replace(Layer.mock(SessionSuggestion.Service, { generate: () => Effect.void })),
    ],
  ).pipe(Layer.provideMerge(llm)),
)

// Process assertions use POSIX shell commands and signals.
const posix = process.platform === "win32" ? it.live.skip : it.live

const harness = (permissions?: Permission.Ruleset, init?: (dir: string) => Promise<void>) =>
  Effect.gen(function* () {
    const dir = yield* tmpdirScoped()
    if (init) yield* Effect.promise(() => init(dir.path))
    const sessions = yield* Session.Service
    const execution = yield* SessionExecution.Service
    const bus = yield* Bus.Service
    const jobs = yield* Job.Service
    const test = yield* TestLLM.Test
    const db = (yield* Database.Service).db
    const locations = yield* LocationServiceMap.Service
    // A title keeps title generation from consuming scripted model responses.
    const session = yield* sessions.create({
      location: Location.Ref.make({ directory: AbsolutePath.make(dir.path) }),
      title: "Interrupt fixture",
      permissions,
    })
    const location = locations.get(session.location)
    yield* Plugin.Service.use((plugins) => plugins.awaitActivation).pipe(Effect.provide(location))
    yield* Agent.Service.use((agents) =>
      agents.transform((editor) =>
        editor.update(Agent.ID.make("worker"), (agent) => {
          agent.mode = "subagent"
        }),
      ),
    ).pipe(Effect.provide(location))

    // Subscribe before acting so fast events are never missed.
    const observe = <A>(stream: Stream.Stream<A>, predicate: (value: A) => boolean) =>
      stream.pipe(
        Stream.filter(predicate),
        Stream.runHead,
        Effect.map(Option.getOrThrow),
        Effect.forkScoped({ startImmediately: true }),
      )
    const idle = (sessionID: Session.ID) =>
      Effect.gen(function* () {
        yield* sessions.wait(sessionID)
        expect(yield* execution.isActive(sessionID)).toBe(false)
        const row = yield* db
          .select({ claimed: SessionTable.time_suspended, outcome: SessionTable.idle_outcome })
          .from(SessionTable)
          .where(eq(SessionTable.id, sessionID))
          .get()
          .pipe(Effect.orDie)
        return { claimed: row?.claimed !== null, outcome: row?.outcome }
      })
    return {
      dir: dir.path,
      session,
      sessions,
      execution,
      bus,
      jobs,
      test,
      observe,
      idle,
      requests: test.requests().pipe(Effect.map((requests) => requests.length)),
      prompt: (text: string) => sessions.prompt({ sessionID: session.id, text }),
      interrupt: (sessionID = session.id, options?: { readonly resume?: boolean }) =>
        sessions.interrupt(sessionID, { resume: options?.resume ?? false }),
      local: <A, E, R>(effect: Effect.Effect<A, E, R>) => effect.pipe(Effect.provide(location)),
      assistants: (sessionID = session.id) =>
        sessions
          .context(sessionID)
          .pipe(
            Effect.map((messages) =>
              messages.filter((message): message is SessionMessage.Assistant => message.type === "assistant"),
            ),
          ),
    }
  })

const forSession = (sessionID: Session.ID) => (event: { readonly data: { readonly sessionID: string } }) =>
  event.data.sessionID === sessionID

const alive = (pid: number) => {
  try {
    process.kill(pid, 0)
    return true
  } catch {
    return false
  }
}

const waitUntil = (check: () => boolean, timeout = 5_000) =>
  Effect.gen(function* () {
    const deadline = Date.now() + timeout
    while (!check()) {
      if (Date.now() > deadline) return false
      yield* Effect.sleep("20 millis")
    }
    return true
  })

const partialStream = (id: string) =>
  TestLLM.hangAfter(
    LLMEvent.stepStart({ index: 0 }),
    LLMEvent.reasoningStart({ id: `${id}-reasoning` }),
    LLMEvent.reasoningDelta({ id: `${id}-reasoning`, text: "half a thought" }),
    LLMEvent.textStart({ id }),
    LLMEvent.textDelta({ id, text: "partial answer" }),
  )

describe("Session interrupt", () => {
  it.live("stops active model generation and settles a recoverable idle user stop", () =>
    Effect.gen(function* () {
      const h = yield* harness()
      yield* h.test.push(partialStream("streaming"))
      const streamed = yield* h.observe(h.bus.subscribe(SessionEvent.Text.Delta), forSession(h.session.id))
      yield* h.prompt("Stream until stopped")
      yield* Fiber.join(streamed)

      expect(yield* h.interrupt()).toBe(true)
      expect(yield* h.idle(h.session.id)).toEqual({ claimed: false, outcome: "interrupted" })
      expect(yield* h.requests).toBe(1)
      expect(yield* h.assistants()).toMatchObject([
        { error: { type: "aborted", message: "Step interrupted" }, time: { completed: expect.anything() } },
      ])
    }),
  )

  posix("kills a running shell tool process and fails the tool call", () =>
    Effect.gen(function* () {
      const h = yield* harness()
      const pidFile = path.join(h.dir, "shell.pid")
      yield* h.test.push(
        TestLLM.tool("call-long-shell", "shell", {
          command: `echo $$ > '${pidFile}'; exec sleep 60`,
        }),
      )
      yield* h.prompt("Run a long command")
      expect(yield* waitUntil(() => Bun.file(pidFile).size > 0)).toBe(true)
      const pid = Number((yield* Effect.promise(() => Bun.file(pidFile).text())).trim())
      expect(alive(pid)).toBe(true)

      expect(yield* h.interrupt()).toBe(true)
      expect(yield* h.idle(h.session.id)).toEqual({ claimed: false, outcome: "interrupted" })
      expect(yield* waitUntil(() => !alive(pid))).toBe(true)
      expect(yield* h.local(Shell.Service.use((shells) => shells.list()))).toEqual([])
      expect(yield* h.requests).toBe(1)
      expect((yield* h.assistants())[0]?.content).toMatchObject([
        { type: "tool", id: "call-long-shell", state: { status: "error", error: { type: "aborted" } } },
      ])
    }),
  )

  it.live("interrupts a foreground subagent and leaves parent and child idle", () =>
    Effect.gen(function* () {
      const h = yield* harness()
      yield* h.test.push(
        TestLLM.tool("call-subagent", "subagent", {
          agent: "worker",
          description: "child work",
          prompt: "Work until stopped",
          background: false,
        }),
        partialStream("child"),
      )
      const child = yield* h.observe(
        h.bus.subscribe(SessionEvent.Text.Delta),
        (event) => event.data.sessionID !== h.session.id,
      )
      yield* h.prompt("Delegate to a subagent")
      const childID = (yield* Fiber.join(child)).data.sessionID

      expect(yield* h.interrupt()).toBe(true)
      expect(yield* h.idle(h.session.id)).toEqual({ claimed: false, outcome: "interrupted" })
      expect(yield* h.idle(childID)).toEqual({ claimed: false, outcome: "interrupted" })
      expect((yield* h.jobs.get(childID))?.status).toBe("cancelled")
      expect(yield* h.requests).toBe(2)
      expect((yield* h.assistants())[0]?.content).toMatchObject([
        {
          type: "tool",
          id: "call-subagent",
          state: { status: "error", error: { type: "aborted", message: expect.stringContaining(childID) } },
        },
      ])
      expect(yield* h.assistants(childID)).toMatchObject([{ error: { type: "aborted" } }])
    }),
  )

  it.live("stops during provider retry backoff without another attempt", () =>
    Effect.gen(function* () {
      const h = yield* harness()
      yield* h.test.push(
        Stream.fail(
          new AIError({
            reason: new TransportError({ message: "Provider unavailable", transport: "http", operation: "request" }),
          }),
        ),
      )
      const scheduled = yield* h.observe(h.bus.subscribe(SessionEvent.RetryScheduled), forSession(h.session.id))
      yield* h.prompt("Retry until stopped")
      yield* Fiber.join(scheduled)

      expect(yield* h.interrupt()).toBe(true)
      expect(yield* h.idle(h.session.id)).toEqual({ claimed: false, outcome: "interrupted" })
      // The first backoff is at most 2.4s; nothing may wake after it would have fired.
      yield* Effect.sleep("2500 millis")
      expect(yield* h.requests).toBe(1)
      expect(yield* h.execution.isActive(h.session.id)).toBe(false)
      const assistants = yield* h.assistants()
      expect(assistants.every((assistant) => assistant.retry === undefined)).toBe(true)
    }),
  )

  it.live("cancels a pending question form on interrupt", () =>
    Effect.gen(function* () {
      const h = yield* harness()
      yield* h.test.push(
        TestLLM.tool("call-question", "question", {
          questions: [{ question: "Proceed?", header: "Proceed", options: [{ label: "Yes", description: "Go" }] }],
        }),
      )
      const created = yield* h.observe(
        h.bus.subscribe(Form.Event.Created),
        (event) => event.data.form.sessionID === h.session.id,
      )
      const cancelled = yield* h.observe(h.bus.subscribe(Form.Event.Cancelled), forSession(h.session.id))
      yield* h.prompt("Ask me something")
      yield* Fiber.join(created)

      expect(yield* h.interrupt()).toBe(true)
      yield* Fiber.join(cancelled)
      expect(yield* h.idle(h.session.id)).toEqual({ claimed: false, outcome: "interrupted" })
      expect(yield* h.local(Form.Service.use((forms) => forms.list({ sessionID: h.session.id })))).toEqual([])
      expect(yield* h.requests).toBe(1)
    }),
  )

  it.live("withdraws a pending permission request on interrupt", () =>
    Effect.gen(function* () {
      const h = yield* harness()
      yield* h.local(askFor((event) => event.action === "shell"))
      yield* h.test.push(TestLLM.tool("call-ask", "shell", { command: "echo asked" }))
      const asked = yield* h.observe(h.bus.subscribe(Permission.Event.Asked), forSession(h.session.id))
      const replied = yield* h.observe(h.bus.subscribe(Permission.Event.Replied), forSession(h.session.id))
      yield* h.prompt("Run something that needs approval")
      const request = yield* Fiber.join(asked)

      expect(yield* h.interrupt()).toBe(true)
      expect(yield* h.idle(h.session.id)).toEqual({ claimed: false, outcome: "interrupted" })
      expect((yield* Fiber.join(replied)).data).toEqual({
        sessionID: h.session.id,
        requestID: request.data.id,
        reply: "reject",
      })
      expect(yield* h.local(Permission.Service.use((permissions) => permissions.forSession(h.session.id)))).toEqual([])
      expect(yield* h.requests).toBe(1)
    }),
  )

  it.live("treats repeated interrupts as idempotent no-ops", () =>
    Effect.gen(function* () {
      const h = yield* harness()
      yield* h.test.push(partialStream("repeat"))
      const streamed = yield* h.observe(h.bus.subscribe(SessionEvent.Text.Delta), forSession(h.session.id))
      yield* h.prompt("Stream until stopped repeatedly")
      yield* Fiber.join(streamed)

      const results = yield* Effect.all([h.interrupt(), h.interrupt(), h.interrupt()])
      expect(results).toEqual([true, false, false])
      expect(yield* h.idle(h.session.id)).toEqual({ claimed: false, outcome: "interrupted" })
      expect(yield* h.interrupt()).toBe(false)
      expect(yield* h.idle(h.session.id)).toEqual({ claimed: false, outcome: "interrupted" })
      expect(yield* h.requests).toBe(1)
      const interrupted = (yield* h.sessions.context(h.session.id)).filter(
        (message) => message.type === "idle" && message.outcome === "interrupted",
      )
      expect(interrupted).toHaveLength(1)
    }),
  )

  it.live("runs a prompt sent immediately after an interrupt to completion", () =>
    Effect.gen(function* () {
      const h = yield* harness()
      yield* h.test.push(partialStream("first"), TestLLM.text("second answer", "second"))
      const streamed = yield* h.observe(h.bus.subscribe(SessionEvent.Text.Delta), forSession(h.session.id))
      yield* h.prompt("First prompt")
      yield* Fiber.join(streamed)

      expect(yield* h.interrupt()).toBe(true)
      yield* h.prompt("Second prompt")
      expect(yield* h.idle(h.session.id)).toEqual({ claimed: false, outcome: "succeeded" })
      expect(yield* h.requests).toBe(2)
      expect(yield* h.assistants()).toMatchObject([
        { error: { type: "aborted" } },
        { finish: "stop", content: [{ type: "text", text: "second answer" }] },
      ])
      const second = (yield* h.test.requests())[1]
      expect(second && texts(second, "user")).toEqual(["First prompt", "Second prompt"])
      // The stopped step's visible text survives; its unfinished reasoning must not become text.
      expect(second && texts(second, "assistant")).toEqual(["partial answer"])
    }),
  )

  it.live("promotes queued prompts in order, one per turn, when an interrupt continues", () =>
    Effect.gen(function* () {
      const h = yield* harness()
      yield* h.test.push(
        partialStream("first"),
        TestLLM.text("answer one", "queued-one"),
        TestLLM.text("answer two", "queued-two"),
      )
      const streamed = yield* h.observe(h.bus.subscribe(SessionEvent.Text.Delta), forSession(h.session.id))
      yield* h.prompt("Start")
      yield* Fiber.join(streamed)
      yield* h.sessions.prompt({ sessionID: h.session.id, text: "Queued one", delivery: "queue", resume: false })
      yield* h.sessions.prompt({ sessionID: h.session.id, text: "Queued two", delivery: "queue", resume: false })

      expect(yield* h.interrupt(h.session.id, { resume: true })).toBe(true)
      expect(yield* h.idle(h.session.id)).toEqual({ claimed: false, outcome: "succeeded" })

      const requests = yield* h.test.requests()
      expect(requests).toHaveLength(3)
      // Exactly one queued prompt per turn, in the order they were typed: the interrupt
      // delivered the first without another key press and the second followed as its turn ended.
      expect(texts(requests[1]!, "user")).toEqual(["Start", "Queued one"])
      expect(texts(requests[2]!, "user")).toEqual(["Start", "Queued one", "Queued two"])
      expect(yield* h.sessions.inbox(h.session.id)).toEqual([])
    }),
  )

  it.live("re-arms the next queued prompt on a repeated interrupt without losing or doubling one", () =>
    Effect.gen(function* () {
      const h = yield* harness()
      yield* h.test.push(partialStream("first"), partialStream("answer one"), TestLLM.text("answer two", "queued-two"))
      const streamed = yield* h.observe(h.bus.subscribe(SessionEvent.Text.Delta), forSession(h.session.id))
      yield* h.prompt("Start")
      yield* Fiber.join(streamed)
      yield* h.sessions.prompt({ sessionID: h.session.id, text: "Queued one", delivery: "queue", resume: false })
      yield* h.sessions.prompt({ sessionID: h.session.id, text: "Queued two", delivery: "queue", resume: false })

      // The first interrupt makes "Queued one" the running turn; a second interrupt while
      // that turn streams moves on to "Queued two" instead of dropping or repeating one.
      expect(yield* h.interrupt(h.session.id, { resume: true })).toBe(true)
      yield* h.test.wait(2)
      expect(yield* h.interrupt(h.session.id, { resume: true })).toBe(true)
      expect(yield* h.idle(h.session.id)).toEqual({ claimed: false, outcome: "succeeded" })

      const requests = yield* h.test.requests()
      expect(requests).toHaveLength(3)
      expect(texts(requests[1]!, "user")).toEqual(["Start", "Queued one"])
      expect(texts(requests[2]!, "user")).toEqual(["Start", "Queued one", "Queued two"])
      const userTexts = (yield* h.sessions.context(h.session.id)).flatMap((message) =>
        message.type === "user" ? [message.text] : [],
      )
      expect(userTexts).toEqual(["Start", "Queued one", "Queued two"])
      expect(yield* h.sessions.inbox(h.session.id)).toEqual([])
    }),
  )

  it.live("runs a queued control before the prompt it precedes, never as the queued prompt", () =>
    Effect.gen(function* () {
      const h = yield* harness()
      yield* h.test.push(
        partialStream("first"),
        [LLMEvent.textDelta({ id: "summary", text: "## Objective\n- durable summary" })],
        TestLLM.text("answer after control", "after-control"),
      )
      const streamed = yield* h.observe(h.bus.subscribe(SessionEvent.Text.Delta), forSession(h.session.id))
      yield* h.prompt("Start")
      yield* Fiber.join(streamed)
      const compaction = yield* h.sessions.compact({ sessionID: h.session.id, delivery: "queue" })
      yield* h.sessions.prompt({ sessionID: h.session.id, text: "After the control", delivery: "queue", resume: false })

      expect(yield* h.interrupt(h.session.id, { resume: true })).toBe(true)
      expect(yield* h.idle(h.session.id)).toEqual({ claimed: false, outcome: "succeeded" })

      const requests = yield* h.test.requests()
      expect(requests).toHaveLength(3)
      // The control is housekeeping: it is consumed as a compaction at the boundary and
      // never promoted as the user's queued prompt, which becomes the successor turn.
      expect(texts(requests[0]!, "user")).toEqual(["Start"])
      expect(texts(requests[2]!, "user")).toContain("After the control")
      expect(yield* h.sessions.message({ sessionID: h.session.id, messageID: compaction.id })).toMatchObject({
        type: "compaction",
        status: "completed",
      })
      expect(yield* h.sessions.inbox(h.session.id)).toEqual([])
    }),
  )

  it.live("reverts the edits of a stopped step whose end snapshot timed out", () =>
    Effect.gen(function* () {
      const h = yield* harness(undefined, async (dir) => {
        await Bun.write(path.join(dir, "notes.txt"), "original\n")
        await $`git init -q`.cwd(dir).quiet()
        await $`git -c core.fsmonitor=false add .`.cwd(dir).quiet()
      })
      const notes = path.join(h.dir, "notes.txt")
      const later = path.join(h.dir, "later.txt")
      yield* h.test.push(
        TestLLM.hangAfter(
          LLMEvent.stepStart({ index: 0 }),
          LLMEvent.toolCall({ id: "call-edit", name: "write", input: { path: "notes.txt", content: "edited\n" } }),
        ),
        TestLLM.text("second answer", "second"),
      )
      const edited = yield* h.observe(h.bus.subscribe(SessionEvent.Tool.Success), forSession(h.session.id))
      const first = yield* h.prompt("Edit then keep going")
      yield* Fiber.join(edited)
      expect(yield* Effect.promise(() => Bun.file(notes).text())).toBe("edited\n")

      const stalled = yield* Deferred.make<void>()
      slowCapture.next = stalled
      expect(yield* h.interrupt()).toBe(true)
      yield* Deferred.await(stalled)
      expect(yield* h.idle(h.session.id)).toEqual({ claimed: false, outcome: "interrupted" })
      expect((yield* h.assistants())[0]?.snapshot).toEqual({ start: expect.any(String) })

      // Esc then undo: the stopped step's edit is reverted although its end snapshot never landed.
      yield* h.sessions.revert.stage({ sessionID: h.session.id, messageID: first.id })
      expect(yield* Effect.promise(() => Bun.file(notes).text())).toBe("original\n")
      yield* h.sessions.revert.clear(h.session.id)
      expect(yield* Effect.promise(() => Bun.file(notes).text())).toBe("edited\n")

      // A later step bounds the stopped step, so edits made after it are not attributed to the stopped step.
      yield* h.prompt("Second prompt")
      expect(yield* h.idle(h.session.id)).toEqual({ claimed: false, outcome: "succeeded" })
      yield* Effect.promise(() => Bun.write(later, "kept\n"))
      yield* h.sessions.revert.stage({ sessionID: h.session.id, messageID: first.id })
      expect(yield* Effect.promise(() => Bun.file(notes).text())).toBe("original\n")
      expect(yield* Effect.promise(() => Bun.file(later).text())).toBe("kept\n")
    }),
  )

  it.live("keeps edits made after a stopped text-only step whose end snapshot timed out", () =>
    Effect.gen(function* () {
      const h = yield* harness(undefined, async (dir) => {
        await Bun.write(path.join(dir, "notes.txt"), "original\n")
        await $`git init -q`.cwd(dir).quiet()
        await $`git -c core.fsmonitor=false add .`.cwd(dir).quiet()
      })
      const notes = path.join(h.dir, "notes.txt")
      yield* h.test.push(partialStream("text-only"))
      const streamed = yield* h.observe(h.bus.subscribe(SessionEvent.Text.Delta), forSession(h.session.id))
      const prompt = yield* h.prompt("Stream until stopped")
      yield* Fiber.join(streamed)

      const stalled = yield* Deferred.make<void>()
      slowCapture.next = stalled
      expect(yield* h.interrupt()).toBe(true)
      yield* Deferred.await(stalled)
      expect(yield* h.idle(h.session.id)).toEqual({ claimed: false, outcome: "interrupted" })
      expect((yield* h.assistants())[0]?.snapshot).toEqual({ start: expect.any(String) })

      // Without tools the stopped step changed nothing, so undo must not claim the user's own edit.
      yield* Effect.promise(() => Bun.write(notes, "edited by hand\n"))
      yield* h.sessions.revert.stage({ sessionID: h.session.id, messageID: prompt.id })
      expect(yield* Effect.promise(() => Bun.file(notes).text())).toBe("edited by hand\n")
    }),
  )

  posix("parks a background completion that finishes after a user stop", () =>
    Effect.gen(function* () {
      const h = yield* harness()
      yield* h.test.push(
        TestLLM.tool("call-background", "shell", {
          command: "sleep 0.5",
          background: true,
        }),
        partialStream("waiting"),
        TestLLM.text("resumed with notification", "resumed"),
      )
      const streamed = yield* h.observe(h.bus.subscribe(SessionEvent.Text.Delta), forSession(h.session.id))
      const notified = yield* h.observe(
        h.bus.subscribe(SessionEvent.InboxEnqueued),
        (event) => event.data.sessionID === h.session.id && event.data.item.type === "synthetic",
      )
      yield* h.prompt("Start background work")
      yield* Fiber.join(streamed)

      expect(yield* h.interrupt()).toBe(true)
      expect(yield* h.idle(h.session.id)).toEqual({ claimed: false, outcome: "interrupted" })
      yield* Fiber.join(notified)
      yield* Effect.sleep("200 millis")
      expect(yield* h.execution.isActive(h.session.id)).toBe(false)
      expect(yield* h.requests).toBe(2)
      expect((yield* h.sessions.inbox(h.session.id)).map((item) => item.type)).toEqual(["synthetic"])

      yield* h.prompt("Continue")
      expect(yield* h.idle(h.session.id)).toEqual({ claimed: false, outcome: "succeeded" })
      expect(yield* h.requests).toBe(3)
      expect(yield* h.sessions.inbox(h.session.id)).toEqual([])
    }),
  )

  it.live("parks a background subagent completion that finishes after a user stop", () =>
    Effect.gen(function* () {
      const h = yield* harness()
      const release = yield* Deferred.make<void>()
      const parent = [
        TestLLM.tool("call-background-subagent", "subagent", {
          agent: "worker",
          description: "background child",
          prompt: "Finish later",
          background: true,
        }),
        partialStream("parent-waiting"),
        TestLLM.text("parent resumed", "parent-resumed"),
      ]
      yield* h.test.serve((request) =>
        texts(request, "user").some((text) => text.startsWith("You are a subagent"))
          ? Stream.fromEffect(Deferred.await(release)).pipe(
              Stream.flatMap(() => Stream.fromIterable(TestLLM.text("child done", "child-done"))),
            )
          : (parent.shift() ?? []),
      )
      const streamed = yield* h.observe(h.bus.subscribe(SessionEvent.Text.Delta), forSession(h.session.id))
      const notified = yield* h.observe(
        h.bus.subscribe(SessionEvent.InboxEnqueued),
        (event) => event.data.sessionID === h.session.id && event.data.item.type === "synthetic",
      )
      yield* h.prompt("Start a background subagent")
      yield* Fiber.join(streamed)

      expect(yield* h.interrupt()).toBe(true)
      expect(yield* h.idle(h.session.id)).toEqual({ claimed: false, outcome: "interrupted" })
      yield* Deferred.succeed(release, undefined)
      yield* Fiber.join(notified)
      yield* Effect.sleep("200 millis")
      expect(yield* h.execution.isActive(h.session.id)).toBe(false)
      expect(parent).toHaveLength(1)
      expect((yield* h.sessions.inbox(h.session.id)).map((item) => item.type)).toEqual(["synthetic"])

      yield* h.prompt("Continue")
      expect(yield* h.idle(h.session.id)).toEqual({ claimed: false, outcome: "succeeded" })
      expect(parent).toHaveLength(0)
    }),
  )
})

const texts = (request: LLMRequest, role: "user" | "assistant") =>
  request.messages.flatMap((message) =>
    message.role === role ? message.content.flatMap((content) => (content.type === "text" ? [content.text] : [])) : [],
  )
