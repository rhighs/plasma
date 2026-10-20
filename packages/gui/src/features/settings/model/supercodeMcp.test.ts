import { expect, it } from "vitest"
import { parseSupercodeMcpConfig } from "./supercodeMcp"

it("reads a URL as a remote server, a command line as a local server and braces as JSON", () => {
  expect(parseSupercodeMcpConfig(" https://example.com/mcp ")).toEqual({
    type: "remote",
    url: "https://example.com/mcp",
  })
  expect(parseSupercodeMcpConfig("npx -y my-mcp")).toEqual({ type: "local", command: ["npx", "-y", "my-mcp"] })
  expect(parseSupercodeMcpConfig('{"type":"remote","url":"https://a.b"}')).toEqual({
    type: "remote",
    url: "https://a.b",
  })
  expect(() => parseSupercodeMcpConfig('{"url":"x"}')).toThrow()
})
