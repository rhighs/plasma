import { describe, expect, mock, test } from "bun:test"
import type { RemotePairing } from "@supercode/schema/remote-pairing"

/**
 * Bun cannot parse react-native's Flow entry (`import typeof`), so the platform
 * module is stubbed before the module under test is loaded. `pairingOutcome` is
 * pure and never touches a primitive; the stub only lets the graph load.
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

const { pairingOutcome } = await import("../src/screens/pair.js")

const statuses: ReadonlyArray<RemotePairing.Status> = ["pending", "approved", "denied", "expired", "consumed"]
const at = (status: RemotePairing.Status) => ({ status, machine_name: "workstation" })

describe("the pairing decision", () => {
  test("only a pending request is left looking answerable", () => {
    // A spend, settled or refused request that still rendered Approve would be
    // an approval button on a dead code — the one failure this must not have.
    const open = statuses.filter((status) => pairingOutcome(at(status)) === undefined)
    expect(open).toEqual(["pending"])
  })

  test("a paired request names the machine that can now be reached", () => {
    const outcome = pairingOutcome(at("approved"))
    expect(outcome?.tone).toBe("success")
    expect(outcome?.title).toBe("Machine paired")
    expect(outcome?.body).toContain("workstation")
  })

  test("a denied request is stated as an outcome, not as a failure", () => {
    const outcome = pairingOutcome(at("denied"))
    expect(outcome?.tone).toBe("info")
    expect(outcome?.body).toContain("stays unpaired")
  })

  test("an expired or already-used code points at the command that starts a new one", () => {
    for (const status of ["expired", "consumed"] as const) {
      const outcome = pairingOutcome(at(status))
      expect(outcome?.tone).toBe("warning")
      expect(outcome?.body).toContain("supercode remote pair")
    }
    expect(pairingOutcome(at("expired"))?.title).not.toBe(pairingOutcome(at("consumed"))?.title)
  })
})
