import { expect, test } from "bun:test"
import { Launchd } from "../src/services/launchd"

test("launchd label is per channel and file-safe", () => {
  expect(Launchd.label("stable")).toBe("dev.supercode.service.stable")
  expect(Launchd.label("pre view/a")).toBe("dev.supercode.service.pre-view-a")
})

test("launchd plist runs the service at load and restarts only after a crash", () => {
  const text = Launchd.plist({
    channel: "stable",
    command: ["/bin/supercode", "serve", "--service"],
    log: "/tmp/service.log",
    env: { PATH: "/a:/b&c" },
  })
  expect(text).toContain("<key>Label</key><string>dev.supercode.service.stable</string>")
  expect(text).toContain(
    "<array><string>/bin/supercode</string><string>serve</string><string>--service</string></array>",
  )
  expect(text).toContain("<key>RunAtLoad</key><true/>")
  expect(text).toContain("<key>SuccessfulExit</key><false/>")
  expect(text).toContain("<key>PATH</key><string>/a:/b&amp;c</string>")
})
