import os from "node:os"
import path from "node:path"
import { describe, expect, test } from "bun:test"
import { HttpServerRequest } from "effect/unstable/http"
import { requestRef } from "../src/location"

const ref = (url: string, headers?: Record<string, string>) =>
  requestRef(HttpServerRequest.fromWeb(new Request(`http://localhost${url}`, { headers })))

describe("requestRef", () => {
  test("expands a bare tilde query directory to home", () => {
    expect(String(ref("/api/model?location[directory]=~").directory)).toBe(os.homedir())
  })

  test("expands a tilde-prefixed query directory under home", () => {
    expect(String(ref("/api/model?location[directory]=~/work").directory)).toBe(path.join(os.homedir(), "work"))
  })

  test("expands a tilde header directory", () => {
    expect(String(ref("/api/model", { "x-supercode-directory": "~" }).directory)).toBe(os.homedir())
  })

  test("keeps absolute directories", () => {
    expect(String(ref("/api/model?location[directory]=/tmp/x").directory)).toBe("/tmp/x")
  })
})
