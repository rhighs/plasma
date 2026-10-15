import { AnchorStore } from "@supercode/remote-client/anchor-store"
import { describe, expect, test } from "bun:test"

describe("replay anchors", () => {
  test("round-trips through storage and survives a restart", async () => {
    const storage = AnchorStore.memory()
    const first = AnchorStore.make(storage)
    await first.record("mach_1", "ses_1", "msg_7")
    await first.record("mach_2", "ses_9", "msg_3")

    // A restart is a new store over the same storage, nothing shared in memory.
    const second = AnchorStore.make(storage)
    await second.load()
    expect(second.get("mach_1", "ses_1")).toBe("msg_7")
    expect(second.get("mach_2", "ses_9")).toBe("msg_3")
    expect(second.get("mach_1", "ses_9")).toBeUndefined()
  })

  test("the last recorded message wins", async () => {
    const storage = AnchorStore.memory()
    const store = AnchorStore.make(storage)
    await store.record("mach_1", "ses_1", "msg_1")
    await store.record("mach_1", "ses_1", "msg_2")

    const reloaded = AnchorStore.make(storage)
    await reloaded.load()
    expect(reloaded.get("mach_1", "ses_1")).toBe("msg_2")
  })

  test("discards anchors for sessions a machine no longer lists", async () => {
    const storage = AnchorStore.memory()
    const store = AnchorStore.make(storage)
    await store.record("mach_1", "ses_1", "msg_1")
    await store.record("mach_1", "ses_2", "msg_2")
    await store.record("mach_2", "ses_1", "msg_3")

    await store.retain("mach_1", ["ses_1"])

    expect(store.get("mach_1", "ses_1")).toBe("msg_1")
    expect(store.get("mach_1", "ses_2")).toBeUndefined()
    // Another machine's anchors are not this machine's business.
    expect(store.get("mach_2", "ses_1")).toBe("msg_3")

    const reloaded = AnchorStore.make(storage)
    await reloaded.load()
    expect(reloaded.get("mach_1", "ses_2")).toBeUndefined()
    expect(reloaded.get("mach_2", "ses_1")).toBe("msg_3")
  })

  test("forget drops a single session", async () => {
    const storage = AnchorStore.memory()
    const store = AnchorStore.make(storage)
    await store.record("mach_1", "ses_1", "msg_1")
    await store.forget("mach_1", "ses_1")
    expect(store.get("mach_1", "ses_1")).toBeUndefined()

    const reloaded = AnchorStore.make(storage)
    await reloaded.load()
    expect(reloaded.get("mach_1", "ses_1")).toBeUndefined()
  })

  test("a corrupt map reads as empty rather than as a wrong anchor", async () => {
    const store = AnchorStore.make(AnchorStore.memory("not json"))
    await store.load()
    expect(store.get("mach_1", "ses_1")).toBeUndefined()
  })
})
