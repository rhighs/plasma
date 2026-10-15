import { LocalServer } from "@supercode/remote/local-server"
import { describe, expect, test } from "bun:test"

/**
 * The snapshot adapter's mapping, which is where the mistakes live.
 *
 * Fetching is a thin call against the generated client; deciding what a
 * project, a worktree and a running session *are* is the part with edge cases,
 * and it is pure, so it is tested directly.
 */
const project = (id: string, canonical: string, extra: Partial<{ name: string; vcs: string }> = {}) => ({
  id,
  canonical,
  ...extra,
})

const session = (
  id: string,
  directory: string,
  extra: Partial<{ parentID: string; title: string; outcome: "succeeded" | "failed" | "interrupted"; idle: number }> = {},
) => ({
  id,
  ...extra,
  time: { updated: 1_000, idle: extra.idle },
  location: { directory },
})

describe("workspace mapping", () => {
  test("a project becomes a workspace named after it, falling back to its directory", () => {
    const mapped = LocalServer.workspacesFrom(
      [project("prj_1", "/src/supercode", { name: "supercode", vcs: "git" }), project("prj_2", "/src/other")],
      new Map(),
    )

    expect(mapped[0]).toEqual({
      workspace_id: "prj_1",
      project_id: "prj_1",
      kind: "project",
      name: "supercode",
      directory: "/src/supercode",
      vcs: "git",
    })
    expect(mapped[1]?.name).toBe("other")
    expect("vcs" in (mapped[1] ?? {})).toBe(false)
  })

  test("worktrees join their project, and the project root is not repeated as one", () => {
    const mapped = LocalServer.workspacesFrom(
      [project("prj_1", "/src/supercode", { vcs: "git" })],
      new Map([
        [
          "prj_1",
          [{ directory: "/src/supercode" }, { directory: "/src/supercode-worktrees/agent-1" }],
        ],
      ]),
    )

    const kinds = mapped.map((entry) => entry.kind)
    expect(kinds).toEqual(["project", "worktree"])
    expect(mapped[1]?.name).toBe("agent-1")
    expect(mapped[1]?.project_id).toBe("prj_1")
    expect(mapped[1]?.workspace_id).not.toBe(mapped[0]?.workspace_id)
  })

  test("two projects with the same directory name stay distinct", () => {
    const mapped = LocalServer.workspacesFrom([project("prj_1", "/a/work"), project("prj_2", "/b/work")], new Map())
    expect(mapped.map((entry) => entry.name)).toEqual(["work", "work"])
    expect(new Set(mapped.map((entry) => entry.workspace_id)).size).toBe(2)
  })
})

describe("session mapping", () => {
  test("a session with no idle marker is running", () => {
    const workspaces = LocalServer.workspacesFrom([project("prj_1", "/src/supercode")], new Map())
    const mapped = LocalServer.sessionsFrom([session("sc_1", "/src/supercode")], LocalServer.directoryIndex(workspaces))
    expect(mapped[0]?.status).toBe("running")
    expect(mapped[0]?.workspace_id).toBe("prj_1")
  })

  test("an idle marker at or after the last update means idle; a later update means running again", () => {
    const mapped = LocalServer.sessionsFrom(
      [session("sc_idle", "/src/x", { idle: 1_000 }), session("sc_resumed", "/src/x", { idle: 500 })],
      new Map(),
    )
    expect(mapped[0]?.status).toBe("idle")
    expect(mapped[1]?.status).toBe("running")
  })

  test("absent optionals stay absent rather than becoming nulls on the wire", () => {
    const mapped = LocalServer.sessionsFrom([session("sc_1", "/nowhere")], new Map())
    expect("workspace_id" in (mapped[0] ?? {})).toBe(false)
    expect("title" in (mapped[0] ?? {})).toBe(false)
    expect("parent_id" in (mapped[0] ?? {})).toBe(false)
  })

  test("a session in an unknown directory is still reported, just unattached", () => {
    const mapped = LocalServer.sessionsFrom(
      [session("sc_1", "/elsewhere", { title: "Orphan", outcome: "failed" })],
      new Map([["/src/supercode", "prj_1"]]),
    )
    expect(mapped[0]?.title).toBe("Orphan")
    expect(mapped[0]?.outcome).toBe("failed")
    expect(mapped[0]?.workspace_id).toBeUndefined()
  })

  test("child sessions carry their parent so a client can group them", () => {
    const mapped = LocalServer.sessionsFrom([session("sc_child", "/src/x", { parentID: "sc_parent" })], new Map())
    expect(mapped[0]?.parent_id).toBe("sc_parent")
  })
})
