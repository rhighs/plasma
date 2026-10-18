import { describe, expect, test } from "bun:test"
import { Document, Info } from "@supercode/schema/config"
import { AppProcess } from "@supercode/util/process"
import { LayerNode } from "@supercode/util/effect/layer-node"
import { Effect, Layer } from "effect"
import { Config } from "@supercode/core/config"
import { LifecycleHooks } from "@supercode/core/lifecycle-hooks"
import { testEffect } from "./lib/effect"

const layer = (hooks: NonNullable<Info["hooks"]>) =>
  Layer.merge(
    Config.testLayer([new Document({ type: "document", info: new Info({ hooks }) })]),
    LayerNode.compile(AppProcess.node),
  )

const run = (hooks: NonNullable<Info["hooks"]>, input: Partial<LifecycleHooks.RunInput> = {}) =>
  LifecycleHooks.run({
    event: "BeforeTool",
    match: "shell",
    directory: process.cwd(),
    payload: { tool: "shell", input: { command: "rm -rf /" } },
    ...input,
  }).pipe(Effect.provide(layer(hooks)))

const it = testEffect(Layer.empty)

describe("LifecycleHooks", () => {
  test("matches exact names, lists and patterns", () => {
    expect(LifecycleHooks.matches(undefined, "shell")).toBe(true)
    expect(LifecycleHooks.matches("*", undefined)).toBe(true)
    expect(LifecycleHooks.matches("shell", "shell")).toBe(true)
    expect(LifecycleHooks.matches("edit|write", "write")).toBe(true)
    expect(LifecycleHooks.matches("edit|write", "shell")).toBe(false)
    expect(LifecycleHooks.matches("^mcp_.*", "mcp_github")).toBe(true)
    expect(LifecycleHooks.matches("[", "shell")).toBe(false)
  })

  it.live("blocks on exit code 2 with stderr as the reason, and sees the payload on stdin", () =>
    Effect.gen(function* () {
      const outcome = yield* run({
        BeforeTool: [
          {
            command: `input=$(cat); case "$input" in *"rm -rf"*) echo "no deletes ($SUPERCODE_HOOK_EVENT)" >&2; exit 2;; esac`,
            matcher: "shell",
          },
        ],
      })
      expect(outcome).toEqual({ blocked: true, reason: "no deletes (BeforeTool)", context: [] })
    }),
  )

  it.live("skips handlers whose matcher does not match", () =>
    Effect.gen(function* () {
      const outcome = yield* run({ BeforeTool: [{ command: "exit 2", matcher: "edit" }] })
      expect(outcome.blocked).toBe(false)
    }),
  )

  it.live("collects context from plain and JSON output and honors JSON decisions", () =>
    Effect.gen(function* () {
      const outcome = yield* run(
        {
          AfterTool: [
            { command: "echo remember the tests" },
            { command: `echo '{"context": "lint is strict", "decision": "block", "reason": "fix lint first"}'` },
            { command: "echo never runs" },
          ],
        },
        { event: "AfterTool" },
      )
      expect(outcome).toEqual({
        blocked: true,
        reason: "fix lint first",
        context: ["remember the tests", "lint is strict"],
      })
    }),
  )

  it.live("ignores failing and slow handlers", () =>
    Effect.gen(function* () {
      const outcome = yield* run({
        BeforeTool: [{ command: "exit 1" }, { command: "sleep 5", timeout: 100 }, { command: "echo ok" }],
      })
      expect(outcome).toEqual({ blocked: false, context: ["ok"] })
    }),
  )
})
