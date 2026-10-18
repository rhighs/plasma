import { expect, test } from "bun:test"
import { resolveShortcutSurfaces, type ShortcutLookup, type ShortcutSurface } from "../../src/util/shortcuts"

test("state-dependent surfaces hide while their command is unreachable", () => {
  const surfaces: ShortcutSurface[] = [
    { id: "agents.focus", label: "agents", always: true },
    { id: "session.interrupt", label: "interrupt" },
  ]
  const shortcuts: ShortcutLookup = {
    get: (id) => (id === "agents.focus" ? "ctrl+x o" : id === "session.interrupt" ? "ctrl+c" : undefined),
    has: () => true,
    reachable: (id) => id === "agents.focus",
    leader: (id) => (id === "agents.focus" ? ["ctrl+x o"] : []),
  }
  // The stable discovery hint stays; the interrupt hint disappears when another command owns ctrl+c.
  expect(resolveShortcutSurfaces(surfaces, shortcuts)).toEqual([
    { id: "agents.focus", key: "ctrl+x o", label: "agents" },
  ])
  expect(resolveShortcutSurfaces(surfaces, { ...shortcuts, reachable: () => true })).toEqual([
    { id: "agents.focus", key: "ctrl+x o", label: "agents" },
    { id: "session.interrupt", key: "ctrl+c", label: "interrupt" },
  ])
})

test("falls back to the advertised slash command when nothing is bound", () => {
  const surfaces: ShortcutSurface[] = [{ id: "mcp.list", label: "mcp servers", fallback: "/mcps", always: true }]
  expect(
    resolveShortcutSurfaces(surfaces, {
      get: () => undefined,
      has: () => true,
      reachable: () => true,
      leader: () => [],
    }),
  ).toEqual([{ id: "mcp.list", key: "/mcps", label: "mcp servers" }])
})

test("drops surfaces for commands this build does not register", () => {
  const surfaces: ShortcutSurface[] = [{ id: "ghost.command", label: "ghost", always: true }]
  expect(
    resolveShortcutSurfaces(surfaces, {
      get: () => "ctrl+g",
      has: () => false,
      reachable: () => true,
      leader: () => [],
    }),
  ).toEqual([])
})
