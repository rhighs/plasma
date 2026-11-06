import { expect, test } from "bun:test"
import { Env } from "../src/env"

test("session environment omits server credentials", () => {
  const previousPassword = process.env.PLASMA_PASSWORD
  const previousValue = process.env.PLASMA_SESSION_ENV_TEST
  process.env.PLASMA_PASSWORD = "password"
  process.env.PLASMA_SESSION_ENV_TEST = "included"

  const environment = Env.session()

  if (previousPassword === undefined) delete process.env.PLASMA_PASSWORD
  else process.env.PLASMA_PASSWORD = previousPassword
  if (previousValue === undefined) delete process.env.PLASMA_SESSION_ENV_TEST
  else process.env.PLASMA_SESSION_ENV_TEST = previousValue

  expect(environment.PLASMA_PASSWORD).toBeUndefined()
  expect(environment.PLASMA_SESSION_ENV_TEST).toBe("included")
})
