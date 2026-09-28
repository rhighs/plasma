import { expect, test } from "bun:test"
import { sessionEpilogue } from "../../src/util/presentation"
import { wordmark } from "../../src/logo"

test("formats session continuation summary", () => {
  const epilogue = sessionEpilogue({ title: "A session", sessionID: "ses_123" })
  expect(epilogue).toContain("A session")
  expect(epilogue).toContain("supercode -s ses_123")
})

test("prints the supercode wordmark with the accent only on the mark", () => {
  const plain = sessionEpilogue({ title: "A session", sessionID: "ses_123" }).replace(/\x1b\[[0-9;]*m/g, "")
  for (const line of wordmark) expect(plain).toContain(line.trimEnd())
  expect(plain).toContain("◆")
  expect(plain).not.toMatch(/[█▀▄]/)
  expect(sessionEpilogue({ title: "t" })).toContain("\x1b[38;2;61;90;254m◆\x1b[0m")
})
