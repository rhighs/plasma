import { expect, test } from "bun:test"
import { directory, json } from "../fixture/tui-client"
import { tmpdir } from "../fixture/fixture"
import { createAppFixture } from "../fixture/app"

const suggestion = "Run the failing tests and fix the assertion"

async function setupApp(dir: string, onPrompt: (body: unknown) => void) {
  const location = { directory, project: { id: "project", directory, canonical: directory } }
  const session = {
    id: `ses_${crypto.randomUUID()}`,
    projectID: "project",
    title: "Prompt suggestion fixture",
    agent: "build",
    model: { providerID: "demo", id: "opus" },
    location: { directory },
    cost: 0,
    tokens: { input: 0, output: 0, reasoning: 0, cache: { read: 0, write: 0 } },
    time: { created: 0, updated: 0 },
  }
  const setup = await createAppFixture({
    width: 100,
    height: 24,
    state: dir,
    config: { animations: false },
    args: { sessionID: session.id },
    fetch: async (url, request) => {
      if (url.pathname === "/api/location") return json(location)
      if (url.pathname === "/api/agent")
        return json({ location, data: [{ id: "build", mode: "primary", hidden: false, permissions: [] }] })
      if (url.pathname === "/api/provider") return json({ location, data: [{ id: "demo", name: "Demo" }] })
      if (url.pathname === "/api/model")
        return json({
          location,
          data: [
            {
              id: "opus",
              providerID: "demo",
              name: "opus-4",
              variants: [],
              cost: [],
              time: { released: 0 },
              limit: { context: 100_000 },
            },
          ],
        })
      if (url.pathname === `/api/session/${session.id}`) return json({ data: session })
      if (/^\/api\/session\/[^/]+\/(agent|model)$/.test(url.pathname)) return new Response(null, { status: 204 })
      if (/^\/api\/session\/[^/]+\/prompt$/.test(url.pathname)) {
        onPrompt(await request.clone().json())
        return new Response(null, { status: 204 })
      }
      if (/^\/api\/session\/[^/]+\/(message|inbox|permission)$/.test(url.pathname))
        return json({ data: [], cursor: {} })
    },
  })
  const suggest = () =>
    setup.events.emit({
      id: `evt_suggestion_${crypto.randomUUID()}`,
      created: 1,
      type: "session.prompt.suggestion",
      data: { sessionID: session.id, suggestion },
    })
  return {
    setup,
    suggest,
    sessionID: session.id,
    async [Symbol.asyncDispose]() {
      await setup[Symbol.asyncDispose]()
    },
  }
}

test("shows the suggested prompt as ghost text and accepts it with tab without submitting", async () => {
  await using state = await tmpdir()
  const prompts: unknown[] = []
  await using fixture = await setupApp(state.path, (body) => prompts.push(body))
  const { setup, suggest } = fixture
  await setup.ready
  await setup.waitForFrame((f) => /^\s*› /m.test(f), { maxPasses: 400 })

  suggest()
  const ghost = await setup.waitForFrame((f) => f.includes(suggestion), { maxPasses: 200 })
  expect(ghost).toContain(suggestion)
  expect(prompts).toEqual([])

  setup.mockInput.pressTab()
  const accepted = await setup.waitForFrame(
    (f) => f.split("\n").some((line) => line.includes(suggestion) && line.trimStart().startsWith("›")),
    { maxPasses: 200 },
  )
  expect(accepted).toContain(suggestion)
  expect(prompts).toEqual([])

  // Accepting filled the input: typing appends to the suggestion instead of replacing it.
  await setup.mockInput.typeText(" please")
  await setup.waitForFrame((f) => f.includes(`${suggestion} please`), { maxPasses: 200 })

  setup.mockInput.pressEnter()
  await setup.waitForFrame(() => prompts.length > 0, { maxPasses: 200 })
  expect(prompts[0]).toMatchObject({ text: `${suggestion} please` })
})

test("typing dismisses the suggestion", async () => {
  await using state = await tmpdir()
  await using fixture = await setupApp(state.path, () => {})
  const { setup, suggest } = fixture
  await setup.ready
  await setup.waitForFrame((f) => /^\s*› /m.test(f), { maxPasses: 400 })

  suggest()
  await setup.waitForFrame((f) => f.includes(suggestion), { maxPasses: 200 })

  await setup.mockInput.typeText("x")
  await setup.waitForFrame((f) => !f.includes(suggestion), { maxPasses: 200 })
})

test("marks the suggestion with an arrow instead of the placeholder", async () => {
  await using state = await tmpdir()
  await using fixture = await setupApp(state.path, () => {})
  const { setup, suggest } = fixture
  await setup.ready
  await setup.waitForFrame((f) => /^\s*› /m.test(f), { maxPasses: 400 })

  suggest()
  const ghost = await setup.waitForFrame((f) => f.includes(`→ ${suggestion}`), { maxPasses: 200 })
  expect(ghost).toContain(`→ ${suggestion}`)
  expect(ghost).not.toContain("ask anything, supercode will plan and act")

  const spans = setup.captureSpans().lines.flatMap((line) => line.spans)
  const marker = spans.find((item) => item.text.includes("→"))
  const text = spans.find((item) => item.text.includes(suggestion))
  expect(marker?.fg.toInts()).not.toEqual(text?.fg.toInts())
})
