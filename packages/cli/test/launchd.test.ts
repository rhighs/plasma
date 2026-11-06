import { expect, test } from "bun:test"
import { Launchd } from "../src/services/launchd"

test("launchd label is per channel and file-safe", () => {
  expect(Launchd.label("stable")).toBe("dev.plasma.service.stable")
  expect(Launchd.label("pre view/a")).toBe("dev.plasma.service.pre-view-a")
})

test("launchd plist runs the service at load and restarts only after a crash", () => {
  const text = Launchd.plist({
    channel: "stable",
    command: ["/bin/plasma", "serve", "--service"],
    log: "/tmp/service.log",
    env: { PATH: "/a:/b&c" },
  })
  expect(text).toContain("<key>Label</key><string>dev.plasma.service.stable</string>")
  expect(text).toContain("<array><string>/bin/plasma</string><string>serve</string><string>--service</string></array>")
  expect(text).toContain("<key>RunAtLoad</key><true/>")
  expect(text).toContain("<key>SuccessfulExit</key><false/>")
  expect(text).toContain("<key>PATH</key><string>/a:/b&amp;c</string>")
})
