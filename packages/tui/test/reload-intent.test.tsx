import { expect, test } from "bun:test"
import { restoredSessionRoute, type TuiReloadState } from "../src/app"
import { decodeInitialRoute } from "../src/context/route"
import { createAppFixture } from "./fixture/app"
import { tmpdir } from "./fixture/fixture"
import { directory, json } from "./fixture/tui-client"

test("reload startup restores only validated home locations", () => {
  expect(decodeInitialRoute({ type: "home", location: { directory: "/workspace", workspaceID: "workspace" } })).toEqual(
    { type: "home", location: { directory: "/workspace", workspaceID: "workspace" } },
  )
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
  // A scoped state directory keeps the restored session route inside this fixture;
  // the shared global node would leak it into every later app in the process.
  await using state = await tmpdir()
  await using setup = await createAppFixture({
    args: { sessionID: "ses_reload" },
    state: state.path,
    // Restoring a session route reads its transcript window; serve it so the
    // app does not fail refreshes that no assertion here covers.
    fetch: (url) => {
      const reloadSession = {
        id: "ses_reload",
        projectID: "proj_test",
        location: { directory },
        title: "Reload",
        cost: 0,
        tokens: { input: 0, output: 0, reasoning: 0, cache: { read: 0, write: 0 } },
        time: { created: 0, updated: 0 },
      }
      if (url.pathname === "/api/session/ses_reload") return json({ data: reloadSession })
      if (url.pathname === "/api/session/ses_reload/message") return json({ data: [], cursor: {} })
      if (url.pathname === "/api/session/ses_reload/inbox" || url.pathname === "/api/session/ses_reload/permission")
        return json({ data: [] })
      return undefined
    },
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
