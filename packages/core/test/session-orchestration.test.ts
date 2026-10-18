import { describe, expect } from "bun:test"
import { Effect } from "effect"
import { AppNodeBuilder } from "@supercode/core/effect/app-node-builder"
import { Bus } from "@supercode/core/bus"
import { Channel } from "@supercode/core/channel"
import { Database } from "@supercode/core/database/database"
import { Location } from "@supercode/core/location"
import { LocationServiceMap } from "@supercode/core/location-service-map"
import { Mailbox } from "@supercode/core/mailbox"
import { AbsolutePath } from "@supercode/core/schema"
import { Session } from "@supercode/core/session"
import { SessionOrchestration } from "@supercode/core/session/orchestration"
import { SessionSystemPrompt } from "@supercode/core/session/system-prompt"
import { Task } from "@supercode/core/task"
import { LayerNode } from "@supercode/util/effect/layer-node"
import { Global } from "@supercode/util/global"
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

  it.effect("describes Supercode's capabilities in the system prompt", () =>
    Effect.sync(() => {
      const prompt = SessionSystemPrompt.make([])
      expect(prompt).toContain("# Supercode")
      expect(prompt).toContain("`ultra`")
      expect(prompt).toContain("/goal")
      expect(prompt).not.toContain("Do not spawn subagents")
    }),
  )
})
