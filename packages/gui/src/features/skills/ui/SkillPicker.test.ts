import { createElement } from "react"
import { renderToStaticMarkup } from "react-dom/server"
import { describe, expect, it, vi } from "vitest"
import { SkillPicker } from "./SkillPicker"
import { nativeCommandInvocation } from "../../../integrations/harness/core/nativeCommands"
import { PLAN_COMMAND } from "../../sessions/model/plan"
import { COMPACT_COMMAND } from "../../sessions/model/compact"
import { SESSION_FOLDER_COMMAND } from "../../sessions/model/sessionFolderCommand"
import type { Skill } from "../model/skills"

describe("native command picker", () => {
  it("renders server skills without offering local creation and reports catalog failures", () => {
    const html = renderToStaticMarkup(
      createElement(SkillPicker, {
        skills: [
          {
            kind: "server",
            id: "remote-id",
            name: "review",
            invocation: "review",
            source: "supercode",
            path: "/remote/review",
            description: "Review code",
            scope: "server",
          },
        ],
        query: "",
        active: 0,
        creating: false,
        cwd: "/remote",
        showCreate: false,
        status: "Server skills unavailable",
        onActive: vi.fn(),
        onPick: vi.fn(),
        onStartCreate: vi.fn(),
        onCancelCreate: vi.fn(),
        onCreate: vi.fn(),
      }),
    )
    expect(html).toContain("/review")
    expect(html).toContain(">server</span>")
    expect(html).toContain("Server skills unavailable")
    expect(html).not.toContain("New skill")
  })
  it("renders native commands and argument hints alongside Supercode shortcuts", () => {
    // The native catalog comes from whichever harness adapter exposes a
    // command provider; the picker only sees the parsed NativeCommands.
    const native: Skill[] = [
      {
        kind: "native",
        name: "plan",
        invocation: nativeCommandInvocation("claude", "plan"),
        source: "claude",
        origin: "builtin",
        description: "Claude planning",
      },
      {
        kind: "native",
        name: "compact",
        invocation: nativeCommandInvocation("claude", "compact"),
        source: "claude",
        origin: "builtin",
        description: "",
        inputHint: "[instructions]",
      },
      {
        kind: "native",
        name: "workflow",
        invocation: "workflow",
        source: "claude",
        origin: "custom",
        description: "Choose planners and reviewers",
        inputHint: "<reviewer> [path]",
      },
      {
        kind: "native",
        name: "mcp",
        invocation: "mcp",
        source: "claude",
        origin: "builtin",
        description: "",
        subcommands: [{ name: "list", usage: "list --all" }],
      },
    ]
    const html = renderToStaticMarkup(
      createElement(SkillPicker, {
        skills: [SESSION_FOLDER_COMMAND, PLAN_COMMAND, COMPACT_COMMAND, ...native],
        query: "",
        active: 0,
        creating: false,
        cwd: "/repo",
        onActive: vi.fn(),
        onPick: vi.fn(),
        onStartCreate: vi.fn(),
        onCancelCreate: vi.fn(),
        onCreate: vi.fn(),
      }),
    )
    expect(html).toContain("/claude:plan")
    expect(html).toContain("/claude:compact")
    expect(html).toContain("/plan")
    expect(html).toContain("/compact")
    expect(html).toContain("/add-to-folder")
    expect(html).toContain("/workflow")
    expect(html).toContain("Choose planners and reviewers")
    expect(html).toContain("&lt;reviewer&gt; [path]")
    expect(html).toContain("claude · custom")
    expect(html).toContain("list --all")
  })
})
