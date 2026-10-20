import { expect, test } from "bun:test"
import { Schema } from "effect"
import { EnduranceReportInput } from "../src/groups/report.js"

const base = {
  server: "endurance",
  board: "supercode",
  key: "draft-0001",
  title: "Broken",
  expected: "",
  actual: "",
  steps: "",
  evidence: "{}",
}

test("a report is only accepted with explicit confirmation", () => {
  const decode = Schema.decodeUnknownOption(EnduranceReportInput)
  expect(decode({ ...base, confirm: true })._tag).toBe("Some")
  expect(decode({ ...base, confirm: false })._tag).toBe("None")
  expect(decode(base)._tag).toBe("None")
  expect(decode({ ...base, confirm: true, key: "short" })._tag).toBe("None")
})
