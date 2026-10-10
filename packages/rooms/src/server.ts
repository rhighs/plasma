import { Plugin } from "@supercode/plugin/effect"
import { Effect } from "effect"
import { watchAlive } from "./alive.js"
import { registerRoomTool } from "./tool.js"

export const effect = Effect.fn("Rooms.Plugin")(function* (ctx: Plugin.Context) {
  yield* registerRoomTool(ctx)
  yield* watchAlive(ctx)
})

export default Plugin.define({ id: "supercode.rooms", effect })
