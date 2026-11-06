import { expect, test } from "bun:test"
import { ServerAuth } from "@plasma/server/auth"
import { Option, Redacted } from "effect"

test("accepts only the fixed plasma username", () => {
  const config = { password: Option.some("secret"), username: "plasma" }
  expect(ServerAuth.authorized({ username: "plasma", password: Redacted.make("secret") }, config)).toBe(true)
  expect(ServerAuth.authorized({ username: "custom", password: Redacted.make("secret") }, config)).toBe(false)
})
