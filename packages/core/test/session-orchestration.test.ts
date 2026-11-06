import { describe, expect } from "bun:test"
import { Effect } from "effect"
import { AppNodeBuilder } from "@plasma/core/effect/app-node-builder"
import { Bus } from "@plasma/core/bus"
import { Channel } from "@plasma/core/channel"
import { Database } from "@plasma/core/database/database"
import { Location } from "@plasma/core/location"
import { LocationServiceMap } from "@plasma/core/location-service-map"
import { Mailbox } from "@plasma/core/mailbox"
import { AbsolutePath } from "@plasma/core/schema"
import { Session } from "@plasma/core/session"
import { SessionOrchestration } from "@plasma/core/session/orchestration"
import { SessionSystemPrompt } from "@plasma/core/session/system-prompt"
import { Task } from "@plasma/core/task"
import type { Workflow } from "@plasma/schema/workflow"
import { WorkflowRunTable, WorkflowStepTable } from "@plasma/core/workflow/sql"
import { LayerNode } from "@plasma/util/effect/layer-node"
import { Global } from "@plasma/util/global"
import { tempGlobalLayer } from "./fixture/global"
import { offlineModels } from "./fixture/models"
import { tmpdirScoped } from "./fixture/tmpdir"
import { testEffect } from "./lib/effect"
import { readInitial, readUpdate } from "./lib/instructions"

const it = testEffect(
  AppNodeBuilder.build(
    LayerNode.group([
      Database.node,
      Bus.node,
      Session.node,
      LocationServiceMap.node,
      Task.node,
      Mailbox.node,
      Channel.node,
      SessionOrchestration.node,
    ]),
    [
      Global.node.replace(tempGlobalLayer),
      offlineModels,
      Location.node.replace(Location.boundNode({ directory: AbsolutePath.make("/project") })),
    ],
  ),
)

describe("SessionOrchestration", () => {
  it.live("renders available workflows for a default session and tracks orchestration state", () =>
    Effect.gen(function* () {
      const dir = yield* tmpdirScoped()
      const sessions = yield* Session.Service
      const session = yield* sessions.create({
        location: Location.Ref.make({ directory: AbsolutePath.make(dir.path) }),
      })
      const sources = yield* (yield* SessionOrchestration.Service).load(session.id)

      const initial = yield* readInitial(sources)
      expect(initial.text).toContain("<name>ultra</name>")
      expect(initial.text).toContain("/goal")
      expect(initial.text).not.toContain("# Orchestration state")

      const tasks = yield* Task.Service
      const task = yield* tasks.create({ title: "Write the parser", parentID: session.id })
      yield* (yield* Mailbox.Service).send({ from: "user", to: session.id, text: "ping" })
      const busy = yield* readUpdate(sources, initial)
      expect(busy.text).toContain("# Orchestration state")
      expect(busy.text).toContain(`- ${task.id} [${task.status}] Write the parser`)
      expect(busy.text).toContain("Unread messages: 1")

      const child = yield* sessions.create({ parentID: session.id })
      const nested = yield* readInitial(yield* (yield* SessionOrchestration.Service).load(child.id))
      expect(nested.text).not.toContain("<available_workflows>")
      expect(nested.text).toContain("Write the parser")
    }),
  )

  it.live("names the phase the run is in, not the last declared phase", () =>
    Effect.gen(function* () {
      const dir = yield* tmpdirScoped()
      const sessions = yield* Session.Service
      const session = yield* sessions.create({
        location: Location.Ref.make({ directory: AbsolutePath.make(dir.path) }),
      })
      const { db } = yield* Database.Service
      const runID = "run" as Workflow.RunID
      yield* db
        .insert(WorkflowRunTable)
        .values([{ id: runID, session_id: session.id, workflow: "test", source: "dynamic", status: "running" }])
        .run()
      // A declared phase is a pending row written before the run starts, so the newest row is the last phase.
      const phases: (typeof WorkflowStepTable.$inferInsert)[] = ["Design", "Catalog", "Review"].map((title, index) => ({
        run_id: runID,
        id: `phase#${index + 1}`,
        kind: "phase",
        title,
        state: index === 0 ? "running" : "pending",
        attempt: 1,
        fingerprint: "",
        time_created: index + 1,
        time_started: index === 0 ? 100 : null,
      }))
      yield* db.insert(WorkflowStepTable).values(phases).run()

      const state = yield* readInitial(yield* (yield* SessionOrchestration.Service).load(session.id))
      expect(state.text).toContain("phase: Design")
      expect(state.text).not.toContain("phase: Review")
    }),
  )

  it.live("renders a compact channel digest separate from the orchestration state", () =>
    Effect.gen(function* () {
      const dir = yield* tmpdirScoped()
      const sessions = yield* Session.Service
      const root = yield* sessions.create({
        location: Location.Ref.make({ directory: AbsolutePath.make(dir.path) }),
      })
      const child = yield* sessions.create({ parentID: root.id })
      const orchestration = yield* SessionOrchestration.Service
      const sources = yield* orchestration.load(child.id)
      const initial = yield* readInitial(sources)
      expect(initial.text).not.toContain("# Channels")

      const channels = yield* Channel.Service
      const tree = yield* channels.resolve({ sessionID: root.id }, "#tree")
      yield* channels.post({ sessionID: root.id, channelID: tree.id, text: "secret plan details" })
      const unread = yield* readUpdate(sources, initial)
      expect(unread.text).toContain("# Channels")
      expect(unread.text).toContain(`#tree 1 unread (last: ${root.id})`)
      expect(unread.text).not.toContain("secret plan details")
      expect(unread.text).not.toContain("# Orchestration state")

      yield* channels.post({ sessionID: root.id, channelID: tree.id, text: `@${child.id} please review` })
      const mentioned = yield* readUpdate(sources, unread)
      expect(mentioned.text).toContain(`#tree 2 unread · 1 mention (last: ${root.id})`)

      yield* channels.read({ sessionID: child.id, channelID: tree.id })
      expect((yield* readUpdate(sources, mentioned)).text).toContain("No unread channel posts.")
    }),
  )

  it.effect("describes Plasma's capabilities in the system prompt", () =>
    Effect.sync(() => {
      const prompt = SessionSystemPrompt.make([])
      expect(prompt).toContain("# Plasma")
      expect(prompt).toContain("`ultra`")
      expect(prompt).toContain("/goal")
      expect(prompt).not.toContain("Do not spawn subagents")
    }),
  )
})
