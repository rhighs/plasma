// @vitest-environment happy-dom
import { act, createElement } from "react"
import { createRoot, type Root } from "react-dom/client"
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest"
import { registerHarness, type HarnessAdapter } from "../../../integrations/harness/core/registry"
import { invalidateSkills } from "../model/skills"
import { SkillsPage } from "./SkillsPage"
import { SUPERCODE_CONNECTION_CHANGE_EVENT } from "../../../integrations/harness/providers/supercode/supercodeTransport"

describe("server-backed Skills settings", () => {
  let container: HTMLDivElement
  let root: Root
  const listSkills = vi.fn()

  beforeEach(() => {
    vi.stubGlobal("IS_REACT_ACT_ENVIRONMENT", true)
    container = document.createElement("div")
    document.body.append(container)
    root = createRoot(container)
    invalidateSkills()
    listSkills.mockReset()
    registerHarness({ id: "supercode", live: true, listSkills } as HarnessAdapter)
  })

  afterEach(() => {
    act(() => root.unmount())
    container.remove()
    vi.unstubAllGlobals()
  })

  it("shows server metadata for the current location without local create, disable or private body controls", async () => {
    listSkills.mockImplementation(async (cwd: string) =>
      cwd === "/remote"
        ? [{ id: "server-id", name: "review", description: "Review code", path: "/remote/.agents/review/SKILL.md" }]
        : [],
    )
    await act(async () => root.render(createElement(SkillsPage, { cwd: "/remote" })))
    expect(listSkills).toHaveBeenCalledWith("/remote")
    expect(container.textContent).toContain("/review")
    expect(container.textContent).toContain("Review code")
    expect(container.textContent).not.toContain("Add skill")
    expect(container.querySelector('[role="switch"]')).toBeNull()
    await act(async () => root.render(createElement(SkillsPage, { cwd: "/other" })))
    expect(listSkills).toHaveBeenCalledWith("/other")
    expect(container.textContent).toContain("No skills installed")
    expect(container.textContent).not.toContain("/review")
    listSkills.mockResolvedValue([{ id: "restored", name: "restored", description: "", path: "/other/restored" }])
    await act(async () => window.dispatchEvent(new Event(SUPERCODE_CONNECTION_CHANGE_EVENT)))
    expect(container.textContent).toContain("/restored")
  })

  it("lists every skill source with its state and reports an unreadable root", async () => {
    const listSkillRoots = vi.fn(async () => [
      { source: "/home/u/.codex/skills", type: "directory" as const, status: "loaded" as const, skills: 3 },
      { source: "/home/u/gone", type: "directory" as const, status: "missing" as const, skills: 0 },
      { source: "/home/u/locked", type: "directory" as const, status: "unreadable" as const, skills: 0 },
    ])
    listSkills.mockResolvedValue([])
    registerHarness({ id: "supercode", live: true, listSkills, listSkillRoots } as HarnessAdapter)
    await act(async () => root.render(createElement(SkillsPage, { cwd: "/remote" })))
    expect(listSkillRoots).toHaveBeenCalledWith("/remote")
    const rows = [...container.querySelectorAll('ul[aria-label="Skill sources"] li')].map((li) => li.textContent)
    expect(rows).toEqual(["/home/u/.codex/skillsLoaded3", "/home/u/goneNot found0", "/home/u/lockedCannot be read0"])
  })

  it("keeps the skill list when the sources cannot be loaded", async () => {
    listSkills.mockResolvedValue([{ id: "a", name: "review", description: "", path: "/p" }])
    const listSkillRoots = vi.fn(async () => {
      throw new Error("offline")
    })
    registerHarness({ id: "supercode", live: true, listSkills, listSkillRoots } as HarnessAdapter)
    await act(async () => root.render(createElement(SkillsPage, { cwd: "/remote" })))
    expect(container.textContent).toContain("/review")
    expect(container.textContent).toContain("Could not load skill sources.")
  })

  it("shows an error instead of an empty server catalog when refresh fails", async () => {
    listSkills.mockRejectedValue(new Error("Server offline"))
    await act(async () => root.render(createElement(SkillsPage, { cwd: "/offline" })))
    expect(container.querySelector('[role="alert"]')?.textContent).toContain("Server offline")
    expect(container.textContent).not.toContain("No skills installed")
  })
})
