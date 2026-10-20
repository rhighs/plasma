import { describe, expect, it } from "vitest"
import { MASCOT_GRID, PROJECT_MASCOTS, findMascot, mascotPath, projectMascot } from "./projectMascots"

describe("projectMascots", () => {
  it("keeps every sprite on the shared grid", () => {
    expect(PROJECT_MASCOTS).toHaveLength(10)
    for (const mascot of PROJECT_MASCOTS) {
      for (const frame of [mascot.rest, mascot.talk]) {
        expect(frame).toHaveLength(MASCOT_GRID)
        for (const row of frame) {
          expect(row).toMatch(new RegExp(`^[#.]{${MASCOT_GRID}}$`))
        }
      }
      expect(mascot.restPath).not.toBe("")
      expect(mascot.talkPath).not.toBe("")
      expect(mascot.talkPath).not.toBe(mascot.restPath)
    }
  })

  it("merges filled runs into one rect each", () => {
    expect(mascotPath(["##..###."])).toBe("M0 0h2v1h-2zM4 0h3v1h-3z")
    expect(mascotPath(["........"])).toBe("")
  })

  it("picks the same mascot for the same project", () => {
    expect(projectMascot("~/code/supercode")).toBe(projectMascot("~/code/supercode"))
  })

  it("honors an explicit pick and ignores unknown names", () => {
    expect(projectMascot("alpha", "wisp").name).toBe("wisp")
    expect(projectMascot("alpha", "nope").name).toBe(projectMascot("alpha").name)
    expect(projectMascot("alpha", null).name).toBe(projectMascot("alpha").name)
  })

  it("resolves every inherited name to a distinct current mascot", () => {
    const legacy = ["invader", "ghost", "robot", "cat", "skull", "crab", "mushroom", "rocket", "dino", "frog"]
    const resolved = legacy.map((name) => findMascot(name)?.name)
    expect(resolved.every((name) => name !== undefined)).toBe(true)
    expect(new Set(resolved).size).toBe(legacy.length)
    expect(legacy.some((name) => PROJECT_MASCOTS.some((mascot) => mascot.name === name))).toBe(false)
  })

  it("keeps an explicit legacy pick on its replacement", () => {
    expect(projectMascot("alpha", "cat").name).toBe(findMascot("cat")?.name)
    expect(findMascot("unicorn")).toBeUndefined()
  })

  it("spreads projects across the roster", () => {
    const names = new Set(
      ["alpha", "beta", "gamma", "delta", "epsilon", "zeta", "eta", "theta"].map(
        (project) => projectMascot(project).name,
      ),
    )
    expect(names.size).toBeGreaterThan(3)
  })
})
