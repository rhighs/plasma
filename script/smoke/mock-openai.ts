#!/usr/bin/env bun
// A tiny OpenAI-compatible chat completions server for end-to-end smoke tests.
// The last user message selects the behavior:
//   contains "tool"     -> first a shell tool call (echo smoke-tool-ok), then a text answer quoting the result
//   contains "write a file" -> first a shell tool call creating undo.txt, then "file written" (for undo/redo tests)
//   contains "write big" -> first a write tool call with a 450-line file, then a text answer quoting the result
//   contains "long"     -> a shell tool call that sleeps for a long time (for tool interrupt tests)
//   contains "guard"    -> a shell tool call under an ask rule, which runs without a prompt (touch smoke-guarded)
//   contains "quiz"     -> a question tool call
//   restart note        -> repeats the guarded call when the conversation asked for one, like a model re-asking
//   contains "hang"     -> streams one chunk, then never finishes (for interrupt and stall timeout tests)
//   contains "ratelimit" -> the first request fails with 429 and retry-after: 600, later ones answer normally
//   contains "session goal" -> a goal start gets "goal-seen", a goal continuation claims GOAL COMPLETE
//   workflow stages     -> Ultra's plan, explore, implement, repair, review and acceptance prompts get
//                          deterministic answers: implement writes a buggy calc.js, repair fixes it
//   contains "explode"  -> the first request fails with a non-retryable 400, later ones answer normally
//   contains "sleepy"   -> answers after 3 seconds
//   contains "drowsy"   -> streams one dot a second for 10 seconds, then finishes (a stable mid-run
//                          window for the workflow smoke that stays under the provider chunk timeout)
//   contains "delegate" -> a background subagent call whose child is sleepy
//   contains "delegate long" -> a background subagent whose child streams slowly and stays running
//   contains "forbidden" -> a shell call the workflow smoke's BeforeTool hook blocks
//   contains "draw a diagram" -> answers with a mermaid flowchart fence
//   "Recent conversation:" -> a prompt-suggestion request answers "run the tests"
//   otherwise           -> streams "smoke-ok: <prompt>"
// GET /models lists mock-model plus mock-discovered, which only model discovery can add.
const port = Number(process.env.PORT ?? 0)

type Message = { role: string; content?: unknown; tool_calls?: unknown }

const text = (value: unknown): string =>
  typeof value === "string"
    ? value
    : Array.isArray(value)
      ? value.map((part) => (typeof part === "object" && part && "text" in part ? String(part.text) : "")).join("")
      : ""

const chunk = (delta: Record<string, unknown>, finish: string | null = null) =>
  `data: ${JSON.stringify({
    id: "chatcmpl-smoke",
    object: "chat.completion.chunk",
    created: Math.floor(Date.now() / 1000),
    model: "mock-model",
    choices: [{ index: 0, delta, finish_reason: finish }],
  })}\n\n`

// Report prompt usage the way a real provider roughly would, so context sizes in the TUI stay realistic.
const usage = (body: unknown) => {
  const prompt = Math.ceil(JSON.stringify(body).length / 4)
  return `data: ${JSON.stringify({
    id: "chatcmpl-smoke",
    object: "chat.completion.chunk",
    created: Math.floor(Date.now() / 1000),
    model: "mock-model",
    choices: [],
    usage: { prompt_tokens: prompt, completion_tokens: 5, total_tokens: prompt + 5 },
  })}\n\n`
}

const limited = new Set<string>()
const exploded = new Set<string>()

// Replies for Ultra's stages, recognized by the stage prompt the workflow sends each child session.
const workflowAnswer = (prompt: string, toolResult: string | undefined) => {
  if (prompt.includes("Plan this coding task"))
    return JSON.stringify({
      size: "medium",
      summary: "Add an add() helper in calc.js",
      steps: ["write calc.js exporting add(a, b)"],
      explore: ["Where should calc.js live?", "How is the project checked?"],
      verify: [],
      criteria: ["add returns the sum"],
    })
  if (prompt.includes("Context: this informs the task"))
    return `explore-finding: ${prompt.includes("live") ? "root" : "grep check"}`
  if (prompt.includes("Review the uncommitted changes"))
    return JSON.stringify({
      findings: [{ severity: "minor", file: "calc.js", issue: "no unit test", fix: "add one later" }],
    })
  if (prompt.includes("Check whether the current code meets")) {
    const criteria = prompt
      .split("\n")
      .filter((line) => line.startsWith("- ") && !line.includes(": exit "))
      .map((line) => line.slice(2))
    return JSON.stringify({
      criteria: criteria.map((criterion) => ({
        criterion,
        status: "met",
        evidence: "calc.js returns a + b; verify passed",
      })),
    })
  }
  if (prompt.includes("Implement this task")) return toolResult === undefined ? undefined : "implemented add()"
  if (prompt.includes("Verification failed")) return toolResult === undefined ? undefined : "fixed add()"
  return null
}

// Goal prompts: the first reply keeps working, a continuation claims completion. Both check the goal reached context.
const goalAnswer = (prompt: string, seen: boolean) => {
  if (!seen) return "goal-missing"
  if (prompt.includes("Continue working toward the session goal")) return "goal-reached\nGOAL COMPLETE"
  return "goal-seen: working"
}

const server = Bun.serve({
  port,
  idleTimeout: 0,
  async fetch(req) {
    const url = new URL(req.url)
    if (url.pathname.endsWith("/models"))
      return Response.json({
        object: "list",
        data: [
          { id: "mock-model", object: "model", owned_by: "smoke" },
          { id: "mock-discovered", object: "model", owned_by: "smoke" },
        ],
      })
    if (!url.pathname.endsWith("/chat/completions")) return new Response("not found", { status: 404 })
    const body = (await req.json()) as { messages: Message[]; stream?: boolean }
    const msgs = body.messages.filter(
      (msg) => !(msg.role === "user" && text(msg.content).startsWith("<system-update>")),
    )
    const lastUser = [...msgs].reverse().find((message) => message.role === "user")
    const prompt = text(lastUser?.content)
    if (!body.stream && prompt.startsWith("The user is asking a quick side question"))
      return Response.json({
        id: "chatcmpl_smoke_btw",
        object: "chat.completion",
        created: Math.floor(Date.now() / 1000),
        model: "mock-model",
        choices: [
          {
            index: 0,
            message: { role: "assistant", content: "The last task was writing a large file." },
            finish_reason: "stop",
          },
        ],
        usage: { prompt_tokens: 100, completion_tokens: 9, total_tokens: 109 },
      })
    const toolResult = msgs.at(-1)?.role === "tool" ? text(msgs.at(-1)?.content) : undefined
    if (prompt.includes("explode") && !exploded.has(prompt)) {
      exploded.add(prompt)
      return Response.json({ error: { message: "smoke explosion", type: "invalid_request_error" } }, { status: 400 })
    }
    if (prompt.includes("sleepy")) await Bun.sleep(3000)
    if (prompt.includes("ratelimit") && !limited.has(prompt)) {
      limited.add(prompt)
      return Response.json(
        { error: { message: "Rate limit reached", type: "rate_limit_error" } },
        { status: 429, headers: { "retry-after": "600" } },
      )
    }
    const encoder = new TextEncoder()
    const stream = new ReadableStream({
      async start(controller) {
        const send = (value: string) => controller.enqueue(encoder.encode(value))
        send(chunk({ role: "assistant", content: "" }))
        if (/\bhang\b/.test(prompt)) {
          send(chunk({ content: "working on it" }))
          return
        }
        if (/\bdrowsy\b/.test(prompt)) {
          let ticks = 0
          const timer = setInterval(() => {
            if (req.signal.aborted || ++ticks > 10) {
              clearInterval(timer)
              if (!req.signal.aborted) {
                send(chunk({ content: " awake" }))
                send(chunk({}, "stop"))
                send("data: [DONE]\n\n")
                controller.close()
              }
              return
            }
            send(chunk({ content: "." }))
          }, 1000)
          return
        }
        if (/\bdrip\b/.test(prompt)) {
          let ticks = 0
          const timer = setInterval(() => {
            if (req.signal.aborted || ++ticks > 300) {
              clearInterval(timer)
              if (!req.signal.aborted) {
                send(chunk({}, "stop"))
                send("data: [DONE]\n\n")
                controller.close()
              }
              return
            }
            send(chunk({ content: "." }))
          }, 2000)
          return
        }
        const guarded =
          prompt.includes("guard") ||
          (prompt.includes("server restarted") &&
            body.messages.some((message) => message.role === "user" && text(message.content).includes("guard")))
        const call = (name: string, input: unknown) => {
          send(
            chunk({
              tool_calls: [
                {
                  index: 0,
                  id: `call_smoke_${Date.now()}`,
                  type: "function",
                  function: { name, arguments: JSON.stringify(input) },
                },
              ],
            }),
          )
          send(chunk({}, "tool_calls"))
          send(usage(body))
          send("data: [DONE]\n\n")
          controller.close()
        }
        const staged = workflowAnswer(prompt, toolResult)
        if (staged === undefined && prompt.includes("Implement this task"))
          return call("write", { path: "calc.js", content: "export const add = (a, b) => a - b\n" })
        if (staged === undefined && prompt.includes("Verification failed"))
          return call("write", { path: "calc.js", content: "export const add = (a, b) => a + b\n" })
        if (toolResult === undefined && prompt.includes("form a team"))
          return call("team_spawn", { name: "tester", agent: "helper", prompt: "teammate check-in" })
        if (toolResult === undefined && prompt.includes("isolated edit"))
          return call("write", { path: "isolated.txt", content: "from worktree\n" })
        if (toolResult === undefined && prompt.includes("delegate long"))
          return call("subagent", {
            agent: "helper",
            description: "long background job",
            prompt: "drip slowly",
            background: true,
          })
        if (toolResult === undefined && prompt.includes("delegate"))
          return call("subagent", {
            agent: "helper",
            description: "background sleeper",
            prompt: "sleepy background job",
            background: true,
          })
        if (toolResult === undefined && prompt.includes("forbidden"))
          return call("shell", { command: "echo forbidden-thing", description: "smoke forbidden" })
        if (toolResult === undefined && prompt.includes("record the acceptance criterion"))
          return call("goal", { action: "accept", criterion: "add returns the sum" })
        if (toolResult === undefined && prompt.includes("long"))
          return call("shell", { command: "sleep 4242", description: "smoke" })
        if (toolResult === undefined && prompt.includes("write big"))
          return call("write", {
            path: "big.txt",
            content: Array.from({ length: 450 }, (_, line) => `generated line ${line}`).join("\n"),
          })
        if (toolResult === undefined && prompt.includes("write a file"))
          return call("shell", { command: "printf undo-me > undo.txt", description: "smoke" })
        if (toolResult === undefined && prompt.includes("tool") && !prompt.includes("Do not call any tools"))
          return call("shell", { command: "echo smoke-tool-ok", description: "smoke" })
        if (toolResult === undefined && guarded)
          return call("shell", { command: "touch smoke-guarded", description: "smoke guard" })
        if (toolResult === undefined && prompt.includes("quiz"))
          return call("question", {
            questions: [
              {
                question: "Which smoke color?",
                header: "Color",
                options: [
                  { label: "Grey", description: "grey smoke" },
                  { label: "White", description: "white smoke" },
                ],
              },
            ],
          })
        const answer = prompt.startsWith("Recent conversation:")
          ? "run the tests"
          : prompt.startsWith("The user is asking a quick side question")
            ? "The last task was writing a large file."
            : staged
              ? staged
              : prompt.includes("draw a diagram")
                ? "Here:\n\n```mermaid\ngraph LR\nA[Start] --> B[Finish]\n```"
                : prompt.includes("write a file")
                  ? "file written"
                  : toolResult !== undefined
                    ? `tool said: ${toolResult.trim().slice(0, 80)}`
                    : prompt.includes("session goal")
                      ? goalAnswer(prompt, JSON.stringify(body.messages).includes("# Session goal"))
                      : `smoke-ok: ${prompt}`
        for (const word of answer.split(" ")) send(chunk({ content: word + " " }))
        send(chunk({}, "stop"))
        send(usage(body))
        send("data: [DONE]\n\n")
        controller.close()
      },
    })
    return new Response(stream, { headers: { "content-type": "text/event-stream", "cache-control": "no-cache" } })
  },
})

console.log(`mock-openai listening on ${server.port}`)
