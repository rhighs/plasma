import { expect, test } from "bun:test"
import { Schema } from "effect"
import { SessionID } from "../src/session-id.js"

const decode = Schema.decodeUnknownSync(SessionID)

test("mints pl_ session IDs that sort before older ones", () => {
  const first = SessionID.create()
  const next = SessionID.create()
  expect(first).toMatch(/^pl_[0-9a-f]{12}[0-9A-Za-z]{14}$/)
  expect(next < first).toBe(true)
  expect(first < "ses_000000000000AAAAAAAAAAAAAA").toBe(true)
  expect(first < "sc_000000000000AAAAAAAAAAAAAA").toBe(true)
})

test("accepts stored ses and sc_ IDs and new pl_ IDs", () => {
  expect(decode("ses_fe0123456789AbCdEfGhIjKlMn")).toBe(SessionID.make("ses_fe0123456789AbCdEfGhIjKlMn"))
  expect(decode("pl_fe0123456789AbCdEfGhIjKlMn")).toBe(SessionID.make("pl_fe0123456789AbCdEfGhIjKlMn"))
  expect(decode("sc_fe0123456789AbCdEfGhIjKlMn")).toBe(SessionID.make("sc_fe0123456789AbCdEfGhIjKlMn"))
  expect(SessionID.descending()).toStartWith("pl_")
  expect(() => decode("msg_fe0123456789AbCdEfGhIjKlMn")).toThrow(
    'Expected a string starting with "pl_", "sc_" or "ses"',
  )
  expect(() => decode("sc")).toThrow()
})
