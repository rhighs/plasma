import { createElement } from "react"
import { renderToStaticMarkup } from "react-dom/server"
import { describe, expect, it, vi } from "vitest"
import type { Block } from "../model/session"

// Only Claude is ready on the server in this test.
vi.mock("../../../integrations/harness/providers/supercode/serverHarnessCapabilities", () => ({
  getServerHarnessCapabilitiesSnapshot: () => 0,
  isServerHarnessReady: (harness: string) => harness === "claude",
  refreshServerHarnessCapabilities: () => Promise.resolve(),
  subscribeServerHarnessCapabilities: () => () => undefined,
}))

import { AgentTranscript } from "./AgentTranscript"

describe("second opinion with only one harness installed", () => {
  it("still let the user ask for a second opinion from a different model of the same harness", () => {
    const blocks: Block[] = [
      { id: "user", role: "user", text: "Ship it", durationMs: 5_000 },
      { id: "answer", role: "assistant", text: "Done." },
    ]
    const markup = renderToStaticMarkup(
      createElement(AgentTranscript, {
        blocks,
        harness: "claude",
        onSecondOpinion: () => {},
      }),
    )

    // The button stays enabled when the same harness has another model.
    expect(markup).toContain('aria-label="Second opinion"')
    expect(markup).not.toContain('aria-label="No different model available for a second opinion"')
  })
})
