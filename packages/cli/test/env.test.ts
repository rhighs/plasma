import { expect, test } from "bun:test"
import { Env } from "../src/env"

test("session environment omits server credentials", () => {
  const previousPassword = process.env.SUPERCODE_PASSWORD
  const previousValue = process.env.SUPERCODE_SESSION_ENV_TEST
  process.env.SUPERCODE_PASSWORD = "password"
  process.env.SUPERCODE_SESSION_ENV_TEST = "included"

  const environment = Env.session()

  if (previousPassword === undefined) delete process.env.SUPERCODE_PASSWORD
  else process.env.SUPERCODE_PASSWORD = previousPassword
  if (previousValue === undefined) delete process.env.SUPERCODE_SESSION_ENV_TEST
  else process.env.SUPERCODE_SESSION_ENV_TEST = previousValue

  expect(environment.SUPERCODE_PASSWORD).toBeUndefined()
  expect(environment.SUPERCODE_SESSION_ENV_TEST).toBe("included")
})
