import { describe, expect } from "bun:test"
import { Effect } from "effect"
import { AppNodeBuilder } from "@plasma/core/effect/app-node-builder"
import { Bus } from "@plasma/core/bus"
import { Database } from "@plasma/core/database/database"
import { Location } from "@plasma/core/location"
import { LocationServiceMap } from "@plasma/core/location-service-map"
import { Mailbox } from "@plasma/core/mailbox"
import { AbsolutePath } from "@plasma/core/schema"
import { Session } from "@plasma/core/session"
import { LayerNode } from "@plasma/util/effect/layer-node"
import { Global } from "@plasma/util/global"
import { tempGlobalLayer } from "./fixture/global"
import { offlineModels } from "./fixture/models"
import { tmpdirScoped } from "./fixture/tmpdir"
import { testEffect } from "./lib/effect"

const it = testEffect(
  AppNodeBuilder.build(
    LayerNode.group([Database.node, Bus.node, Session.node, LocationServiceMap.node, Mailbox.node]),
    [Global.node.replace(tempGlobalLayer), offlineModels],
  ),
)

describe("Mailbox.tree", () => {
  it.live("returns every message sent inside one session tree, oldest first", () =>
    Effect.gen(function* () {
      const dir = yield* tmpdirScoped()
      const sessions = yield* Session.Service
      const mailbox = yield* Mailbox.Service
      const location = Location.Ref.make({ directory: AbsolutePath.make(dir.path) })
      const root = yield* sessions.create({ location })
      const child = yield* sessions.create({ parentID: root.id, title: "child" })
      const grandchild = yield* sessions.create({ parentID: child.id, title: "grandchild" })
      const other = yield* sessions.create({ location })

      yield* mailbox.send({ from: root.id, to: child.id, text: "start", resume: false })
      yield* mailbox.send({ from: grandchild.id, to: root.id, kind: "result", text: "done", resume: false })
      yield* mailbox.send({ from: "user", to: grandchild.id, text: "hi", resume: false })
      yield* mailbox.send({ from: "user", to: other.id, text: "elsewhere", resume: false })

      const tree = yield* mailbox.tree(grandchild.id)
      expect(tree.rootID).toBe(root.id)
      expect([...tree.sessions].sort()).toEqual([root.id, child.id, grandchild.id].sort())
      expect(tree.data.map((item) => item.text)).toEqual(["start", "done", "hi"])
      expect(tree.data[1]).toMatchObject({ from: grandchild.id, to: root.id, kind: "result" })

      expect((yield* mailbox.tree(other.id)).data.map((item) => item.text)).toEqual(["elsewhere"])
    }),
  )
})
