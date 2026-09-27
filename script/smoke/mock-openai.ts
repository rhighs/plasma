#!/usr/bin/env bun
// A tiny OpenAI-compatible chat completions server for end-to-end smoke tests.
// The last user message selects the behavior:
//   contains "tool"     -> first a shell tool call (echo smoke-tool-ok), then a text answer quoting the result
//   contains "write a file" -> first a shell tool call creating undo.txt, then "file written" (for undo/redo tests)
//   contains "write big" -> first a write tool call with a 450-line file, then a text answer quoting the result
//   contains "long"     -> a shell tool call that sleeps for a long time (for tool interrupt tests)
//   contains "guard"    -> a shell tool call the smoke config makes ask for permission (touch smoke-guarded)
//   contains "quiz"     -> a question tool call
//   restart note        -> repeats the guarded call when the conversation asked for one, like a model re-asking
//   contains "hang"     -> streams one chunk, then never finishes (for interrupt and stall timeout tests)
//   contains "ratelimit" -> the first request fails with 429 and retry-after: 600, later ones answer normally
//   contains "session goal" -> a goal start gets "goal-seen", a goal continuation claims GOAL COMPLETE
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
    const body = (await req.json()) as { messages: Message[] }
    const lastUser = [...body.messages].reverse().find((message) => message.role === "user")
    const prompt = text(lastUser?.content)
    const toolResult = body.messages.at(-1)?.role === "tool" ? text(body.messages.at(-1)?.content) : undefined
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
        if (prompt.includes("hang")) {
          send(chunk({ content: "working on it" }))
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
        if (toolResult === undefined && prompt.includes("long"))
          return call("shell", { command: "sleep 4242", description: "smoke" })
        if (toolResult === undefined && prompt.includes("write big"))
          return call("write", {
            path: "big.txt",
            content: Array.from({ length: 450 }, (_, line) => `generated line ${line}`).join("\n"),
          })
        if (toolResult === undefined && prompt.includes("write a file"))
          return call("shell", { command: "printf undo-me > undo.txt", description: "smoke" })
        if (toolResult === undefined && prompt.includes("tool"))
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
        const answer = prompt.includes("write a file")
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
