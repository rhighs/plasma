import { describe, expect, mock, test } from "bun:test"

/**
 * Bun cannot parse react-native's Flow entry (`import typeof`), so the platform
 * module is stubbed before the module under test is loaded. The functions under
 * test are pure and never touch a primitive; the stub only lets the graph load.
 */
mock.module("react-native", () => ({
  ActivityIndicator: () => null,
  Pressable: () => null,
  ScrollView: () => null,
  StyleSheet: { hairlineWidth: 1 },
  Text: () => null,
  TextInput: () => null,
  View: () => null,
  useColorScheme: () => "dark",
}))

const { machineStatusLabel, machineStatusLine, presenceColor } = await import("../src/components/machines.js")
const { resolve } = await import("../src/theme/resolve.js")

describe("what a machine row states about its state", () => {
  test("presence paints from the status vocabulary, and a revoked key is its own refusal role", () => {
    const theme = resolve("dark")
    expect(presenceColor(theme, "online")).toBe(theme.status.done)
    expect(presenceColor(theme, "offline")).toBe(theme.status.idle)
    expect(presenceColor(theme, "revoked")).toBe(theme.status.refused)
    // The roles are the theme's, not a private map: a custom theme moves them.
    const custom = resolve("dark", { overrides: { status: { done: "#123456", refused: "#654321" } } })
    expect(presenceColor(custom, "online")).toBe("#123456")
    expect(presenceColor(custom, "revoked")).toBe("#654321")
  })

  test("a live machine is not dated, because its last contact is now", () => {
    const now = 1_000_000_000
    expect(machineStatusLine("online", now - 5 * 60_000, now)).toBe("online")
    expect(machineStatusLine("online", undefined, now)).toBe("online")
  })

  test("an absent machine says when it was last seen", () => {
    const now = 1_000_000_000
    expect(machineStatusLine("offline", now - 5 * 60_000, now)).toBe("offline · last seen 5 min ago")
    expect(machineStatusLine("offline", now - 8 * 86_400_000, now)).toBe("offline · last seen 8 d ago")
  })

  test("a machine that has never reported is said so, not dated to never", () => {
    expect(machineStatusLine("offline", undefined)).toBe("offline · never seen")
  })

  test("a revoked key reads as unpaired, and carries no last-seen claim", () => {
    expect(machineStatusLine("revoked", 1_000_000_000)).toBe("unpaired")
    expect(machineStatusLabel("revoked")).toBe("unpaired")
  })

  test("the bare label stays the bare word, so a caller that composes its own line keeps working", () => {
    expect(machineStatusLabel("online")).toBe("online")
    expect(machineStatusLabel("offline")).toBe("offline")
  })
})
