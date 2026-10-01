import { expect, test } from "bun:test"
import { restoredSessionRoute, type TuiReloadState } from "../src/app"
import { decodeInitialRoute } from "../src/context/route"
import { createAppFixture } from "./fixture/app"
import { directory } from "./fixture/tui-client"

test("reload startup restores only validated home locations", () => {
  expect(
    decodeInitialRoute({ type: "home", location: { directory: "/workspace", workspaceID: "workspace" } }),
  ).toEqual({ type: "home", location: { directory: "/workspace", workspaceID: "workspace" } })
  expect(decodeInitialRoute({ type: "home", location: { directory: 42, workspaceID: "workspace" } })).toEqual({
    type: "home",
  })
})

test("a pending startup prompt is attached to its restored session", () => {
  expect(
    restoredSessionRoute(
      {
        intent: { type: "session", sessionID: "ses_reload" },
        startup: { routeConsumed: true, promptConsumed: false, promptID: "msg_reload" },
      },
      "retry me",
    ),
  ).toEqual({
    type: "session",
    sessionID: "ses_reload",
    prompt: { text: "retry me", files: [], agents: [], pasted: [] },
  })
})

test("the app reports normalized home and session reload state", async () => {
  const states: TuiReloadState[] = []
  const session = Promise.withResolvers<void>()
  const controller = new AbortController()
  await using setup = await createAppFixture({
    args: { sessionID: "ses_reload" },
    reload: {
      signal: controller.signal,
      startup: { routeConsumed: false, promptConsumed: true },
      reportState: (state) => {
        states.push(state)
        if (state.intent.type === "session") session.resolve()
      },
    },
  })
  await setup.ready
  await session.promise
  expect(states).toContainEqual({
    intent: { type: "home", location: { directory } },
    startup: { routeConsumed: false, promptConsumed: true, promptID: undefined },
  })
  expect(states).toContainEqual({
    intent: { type: "session", sessionID: "ses_reload" },
    startup: { routeConsumed: true, promptConsumed: true, promptID: undefined },
  })
}, 15_000)
