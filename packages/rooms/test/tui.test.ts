import { expect, test } from "bun:test"
import type { Context } from "@supercode/plugin/tui/context"
import { TuiRoutes } from "@supercode/plugin/tui"
import rooms from "../tui"
import { ROOMS_REF } from "../src/room"

// The rooms plugin is external to the host, so its navigation must name a host
// route (TuiRoutes) and leave the plugin id off; the TUI resolves it to the
// builtin route of the same name.
test("room creation navigates to the host conversations route by name", () => {
  const navigations: unknown[] = []
  let created: ((event: { data: unknown }) => void) | undefined
  const context = {
    data: {
      session: { root: (sessionID: string) => (sessionID === "ses_child" ? "ses_root" : sessionID) },
      on: (type: string, handler: (event: { data: unknown }) => void) => {
        if (type === "channel.created") created = handler
        return () => {}
      },
    },
    ui: {
      router: {
        current: () => ({ type: "session", sessionID: "ses_child" }),
        navigate: (destination: unknown) => navigations.push(destination),
      },
    },
  } as unknown as Context

  const dispose = rooms.setup(context)
  created?.({ data: { channel: { id: "chn_1", rootID: "ses_root", ruleRef: ROOMS_REF } } })

  expect(navigations).toEqual([
    { type: "plugin", name: TuiRoutes.conversations, data: { sessionID: "ses_root", channelID: "chn_1" } },
  ])
  expect(navigations[0]).not.toHaveProperty("id")
  if (typeof dispose === "function") dispose()
})
