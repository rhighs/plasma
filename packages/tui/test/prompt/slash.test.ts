import { describe, expect, test } from "bun:test"
import type { KeymapCommand } from "@supercode/plugin/tui/context"
import { slashNames, slashToken } from "../../src/component/prompt/slash"

const commands: KeymapCommand[] = [
  {
    id: "workflow.run",
    title: "Workflow",
    slash: { name: "workflow", aliases: ["wf"], arguments: true },
    run: () => {},
  },
  { id: "session.new", title: "New", run: () => {} },
]
const names = slashNames(commands, [{ name: "review" }, { name: "github:triage" }])

describe("slashNames", () => {
  test("collects keymap names, aliases and server commands", () => {
    expect([...names].sort()).toEqual(["github:triage", "review", "wf", "workflow"])
  })
})

describe("slashToken", () => {
  test("marks a known leading command and its alias", () => {
    expect(slashToken("/workflow ultra add retry", names)).toEqual({ name: "workflow", end: 9, known: true })
    expect(slashToken("/wf", names)).toEqual({ name: "wf", end: 3, known: true })
    expect(slashToken("/github:triage 12", names)).toEqual({ name: "github:triage", end: 14, known: true })
  })

  test("marks a finished or unmatched token as unknown", () => {
    expect(slashToken("/nope do it", names)).toEqual({ name: "nope", end: 5, known: false })
    expect(slashToken("/xyz", names)).toEqual({ name: "xyz", end: 4, known: false })
    expect(slashToken("/wor x", names)).toEqual({ name: "wor", end: 4, known: false })
  })

  test("leaves a partial prefix still being typed unmarked", () => {
    expect(slashToken("/wor", names)).toBeUndefined()
    expect(slashToken("/", names)).toBeUndefined()
  })

  test("ignores paths and non-leading slashes", () => {
    expect(slashToken("/usr/bin/env node", names)).toBeUndefined()
    expect(slashToken("run /workflow", names)).toBeUndefined()
    expect(slashToken(" /workflow", names)).toBeUndefined()
  })
})
