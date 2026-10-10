/** @jsxImportSource @opentui/solid */
import { TextAttributes } from "@opentui/core"
import { expect, test } from "bun:test"
import { DialogEffort } from "../../src/component/dialog-effort"
import { agent, model, renderLocal, session } from "../fixture/local"

function ultracodeState(frame: string) {
  const line = frame.split("\n").find((item) => item.includes("Ultracode"))!
  return line.trimEnd().endsWith("on") ? "on" : "off"
}

test("effort picker lists every level and marks the current one", async () => {
  await using setup = await renderLocal({
    models: [model("first", ["low", "medium", "high"])],
    agents: [agent("build", { providerID: "provider", id: "first" })],
  })
  setup.dialog.replace(() => <DialogEffort />)
  const frame = await setup.waitForFrame((text) => text.includes("Faster") && text.includes("Smarter"))
  for (const label of ["auto", "low", "medium", "high"]) expect(frame).toContain(label)
  expect(frame).toContain("Use the default effort level for your model")

  const lines = setup.captureCharFrame().split("\n")
  const track = lines.find((line) => line.includes("Faster") && line.includes("Smarter"))!
  const marker = lines[lines.indexOf(track) + 1]!
  expect(marker.trim()).toBe("▲")
  expect(marker.indexOf("▲")).toBe(track.indexOf("auto") + 2)

  const spans = setup.captureSpans().lines.flatMap((line) => line.spans)
  const selected = spans.find((span) => span.text.trim() === "auto")!
  const other = spans.find((span) => span.text.includes("low"))!
  expect(selected.attributes & TextAttributes.BOLD).not.toBe(0)
  expect(other.attributes & TextAttributes.BOLD).toBe(0)
  expect(selected.fg.toInts()).not.toEqual(other.fg.toInts())
})

test("effort picker keeps every level on one track at 80 columns", async () => {
  await using setup = await renderLocal({
    models: [model("first", ["low", "medium", "high", "xhigh", "max"])],
    agents: [agent("build", { providerID: "provider", id: "first" })],
  })
  setup.dialog.replace(() => <DialogEffort />)
  await setup.waitForFrame((text) => text.includes("Faster"))
  setup.resize(80, 24)
  await setup.waitForFrame((text) => text.includes("max"))
  for (let step = 0; step < 4; step++) {
    setup.mockInput.pressArrow("right")
    await setup.renderOnce()
  }
  const frame = await setup.waitForFrame((text) => text.includes("Extended reasoning"))
  const track = frame.split("\n").find((line) => line.includes("Faster"))!
  expect(track).toContain("Smarter")
  expect(track).toContain("auto")
  expect(track).toContain("max")
  expect(frame).toContain("Extended reasoning with thorough analysis (on supported models)")
})

test("right and left move the effort selection along the track", async () => {
  await using setup = await renderLocal({
    models: [model("first", ["low", "medium", "high"])],
    agents: [agent("build", { providerID: "provider", id: "first" })],
  })
  setup.dialog.replace(() => <DialogEffort />)
  await setup.waitForFrame((text) => text.includes("Faster"))

  setup.mockInput.pressArrow("right")
  await setup.renderOnce()
  const moved = setup.captureCharFrame()
  expect(moved).toContain("Quick, straightforward implementation")
  const lines = moved.split("\n")
  const track = lines.find((line) => line.includes("Faster") && line.includes("Smarter"))!
  const marker = lines[lines.indexOf(track) + 1]!
  expect(marker.indexOf("▲")).toBe(track.indexOf("low") + 1)

  setup.mockInput.pressKey("l")
  await setup.renderOnce()
  expect(setup.captureCharFrame()).toContain("Balanced approach with standard testing")

  setup.mockInput.pressArrow("left")
  await setup.renderOnce()
  expect(setup.captureCharFrame()).toContain("Quick, straightforward implementation")

  setup.mockInput.pressKey("h")
  await setup.renderOnce()
  expect(setup.captureCharFrame()).toContain("Use the default effort level for your model")

  setup.mockInput.pressArrow("left")
  await setup.renderOnce()
  expect(setup.captureCharFrame()).toContain("Use the default effort level for your model")
})

test("confirm applies the selected variant and closes the picker", async () => {
  await using setup = await renderLocal({
    models: [model("first", ["low", "medium", "high"])],
    agents: [agent("build", { providerID: "provider", id: "first" })],
  })
  expect(setup.local.model.variant.current()).toBeUndefined()
  setup.dialog.replace(() => <DialogEffort />)
  await setup.waitForFrame((text) => text.includes("Faster"))
  setup.mockInput.pressArrow("right")
  await setup.renderOnce()
  setup.mockInput.pressArrow("right")
  await setup.renderOnce()
  expect(setup.captureCharFrame()).toContain("Balanced approach with standard testing")
  setup.mockInput.pressEnter()
  await setup.waitFor(() => setup.dialog.stack.length === 0)
  expect(setup.local.model.variant.current()).toBe("medium")
})

test("ultracode row reflects session metadata and confirm writes it", async () => {
  const updates: Array<{ metadata?: { ultracode?: boolean } }> = []
  await using setup = await renderLocal({
    models: [model("first", ["low", "high"])],
    agents: [agent("build", { providerID: "provider", id: "first" })],
    sessions: [session("ses_effort")],
    fetch: async (url, request) => {
      if (request.method === "PATCH" && url.pathname === "/api/session/ses_effort") {
        updates.push(JSON.parse(await request.text()) as { metadata?: { ultracode?: boolean } })
        return new Response(null, { status: 204 })
      }
    },
  })
  setup.route.navigate({ type: "session", sessionID: "ses_effort" })
  setup.data.session.remember({ ...session("ses_effort"), metadata: { ultracode: true } })
  setup.dialog.replace(() => <DialogEffort />)
  const frame = await setup.waitForFrame((text) => text.includes("Ultracode (any effort level, this session only)"))
  expect(frame).toContain("dynamic workflows on every task")
  expect(ultracodeState(frame)).toBe("on")

  setup.mockInput.pressKey("u")
  await setup.renderOnce()
  expect(ultracodeState(setup.captureCharFrame())).toBe("off")

  setup.mockInput.pressEnter()
  await setup.waitFor(() => setup.dialog.stack.length === 0)
  await setup.waitFor(() => updates.length === 1)
  expect(updates[0].metadata).toMatchObject({ ultracode: false })
})

test("without a session the ultracode row is hidden and the variant still applies", async () => {
  await using setup = await renderLocal({
    models: [model("first", ["low"])],
    agents: [agent("build", { providerID: "provider", id: "first" })],
  })
  setup.dialog.replace(() => <DialogEffort />)
  const frame = await setup.waitForFrame((text) => text.includes("Faster"))
  expect(frame).not.toContain("Ultracode")
  setup.mockInput.pressKey("u")
  await setup.renderOnce()
  expect(setup.captureCharFrame()).not.toContain("Ultracode")
  setup.mockInput.pressArrow("right")
  await setup.renderOnce()
  expect(setup.captureCharFrame()).toContain("Quick, straightforward implementation")
  setup.mockInput.pressEnter()
  await setup.waitFor(() => setup.dialog.stack.length === 0)
  expect(setup.local.model.variant.current()).toBe("low")
})

test("escape closes the picker without applying effort or ultracode", async () => {
  const updates: unknown[] = []
  await using setup = await renderLocal({
    models: [model("first", ["low", "high"])],
    agents: [agent("build", { providerID: "provider", id: "first" })],
    sessions: [session("ses_effort")],
    fetch: async (url, request) => {
      if (request.method === "PATCH" && url.pathname === "/api/session/ses_effort") {
        updates.push(JSON.parse(await request.text()))
        return new Response(null, { status: 204 })
      }
    },
  })
  setup.route.navigate({ type: "session", sessionID: "ses_effort" })
  setup.data.session.remember({ ...session("ses_effort"), metadata: { ultracode: false } })
  setup.dialog.replace(() => <DialogEffort />)
  await setup.waitForFrame((text) => text.includes("Ultracode"))
  setup.mockInput.pressArrow("right")
  setup.mockInput.pressKey("u")
  await setup.renderOnce()
  setup.mockInput.pressEscape()
  await setup.waitFor(() => setup.dialog.stack.length === 0)
  expect(setup.local.model.variant.current()).toBeUndefined()
  expect(updates).toHaveLength(0)
})
