import { describe, expect, it, vi } from "vitest"
import { branchBlockedReason, branchFromMessage } from "./branchFromMessage"
import { newSession, type Attachment, type Block, type Session } from "./session"

const user = (id: string, text: string, providerTurnId?: string): Block => ({
  id,
  role: "user",
  text,
  ...(providerTurnId ? { providerTurnId } : {}),
})
const reply = (id: string): Block => ({ id, role: "assistant", text: "ok" })

const source = (overrides: Partial<Session> = {}): Session => ({
  ...newSession("supercode", "/repo", "m"),
  providerSessionId: "sc_orig",
  blocks: [user("u1", "first", "msg_1"), reply("a1"), user("u2", "second", "msg_2"), reply("a2")],
  ...overrides,
})

const seed = () => newSession("supercode", "/repo", "m")

describe("branch from message", () => {
  it("forks before the chosen message and seeds the composer with its text", async () => {
    const session = source()
    const fork = vi.fn(async () => "sc_branch")
    const branch = await branchFromMessage({ session, blockId: "u2", canFork: true, fork, seed: seed() })
    expect(fork).toHaveBeenCalledWith("msg_2")
    expect(branch.providerSessionId).toBe("sc_branch")
    expect(branch.composerSeed).toBe("second")
    expect(branch.blocks.map((block) => block.id)).toEqual(["u1", "a1"])
    expect(branch.blocks.every((block) => block.providerTurnId === undefined)).toBe(true)
    expect(branch.id).not.toBe(session.id)
    expect(session.blocks).toHaveLength(4)
    expect(session.providerSessionId).toBe("sc_orig")
    expect(session.blocks[0].providerTurnId).toBe("msg_1")
  })

  it("surfaces a stale server rejection without producing a session", async () => {
    const fork = vi.fn(async () => {
      throw new Error("message not found")
    })
    await expect(
      branchFromMessage({ session: source(), blockId: "u1", canFork: true, fork, seed: seed() }),
    ).rejects.toThrow("message not found")
  })

  it.each([
    ["an unsupported provider", { canFork: false }, "u2", "cannot branch"],
    ["a busy session", { session: source({ busy: true }) }, "u2", "Wait for the current turn"],
    [
      "an unbound session",
      { session: source({ providerSessionId: undefined }) },
      "u2",
      "Send a message before branching",
    ],
    ["an unknown message", {}, "gone", "no longer in this conversation"],
  ])("does not call the server for %s", async (_, over, blockId, msg) => {
    const fork = vi.fn(async () => "x")
    await expect(
      branchFromMessage({ session: source(), blockId, canFork: true, fork, seed: seed(), ...over }),
    ).rejects.toThrow(msg)
    expect(fork).not.toHaveBeenCalled()
  })

  it("blocks messages with attachments and messages lacking a server id", () => {
    const session = source()
    const attached = { ...user("u", "x", "m"), attachments: [{ id: "f" } as Attachment] }
    expect(branchBlockedReason(session, attached, true)).toContain("attachments")
    expect(branchBlockedReason(session, user("u", "x"), true)).toContain("cannot be branched")
    expect(branchBlockedReason(session, user("u", "x", "m"), true)).toBeUndefined()
  })
})
