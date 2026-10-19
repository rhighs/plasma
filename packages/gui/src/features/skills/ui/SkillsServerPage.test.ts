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

  it("shows an error instead of an empty server catalog when refresh fails", async () => {
    listSkills.mockRejectedValue(new Error("Server offline"))
    await act(async () => root.render(createElement(SkillsPage, { cwd: "/offline" })))
    expect(container.querySelector('[role="alert"]')?.textContent).toContain("Server offline")
    expect(container.textContent).not.toContain("No skills installed")
  })
})
