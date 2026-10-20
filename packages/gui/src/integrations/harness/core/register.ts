import { ensureSupercodeRegistered } from "../providers/supercode/supercodeAdapter"
import { ensureServerHarnessesRegistered } from "./serverHarness"

/** Register the generic server client and explicitly server-owned harnesses. */
export function registerBuiltinHarnesses(): void {
  ensureSupercodeRegistered()
  ensureServerHarnessesRegistered()
}
