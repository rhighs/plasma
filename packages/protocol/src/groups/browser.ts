import { Browser } from "@supercode/schema/browser"
import { Session } from "@supercode/schema/session"
import { Schema } from "effect"
import { HttpApiEndpoint, HttpApiGroup, OpenApi } from "effect/unstable/httpapi"
import {
  ConflictError,
  ForbiddenError,
  InvalidRequestError,
  ServiceUnavailableError,
  SessionNotFoundError,
} from "../errors.js"

const docs = (identifier: string, summary: string, description: string) =>
  OpenApi.annotations({ identifier, summary, description })

const errors = [SessionNotFoundError, ForbiddenError, InvalidRequestError, ConflictError, ServiceUnavailableError]

export const BrowserGroup = HttpApiGroup.make("server.browser")
  .add(
    HttpApiEndpoint.get("browser.status", "/api/browser", {
      success: Browser.Status,
    }).annotateMerge(
      docs(
        "browser.status",
        "Browser bridge status",
        "Report whether the browser bridge and its extension are usable.",
      ),
    ),
  )
  .add(
    HttpApiEndpoint.get("browser.page.list", "/api/session/:sessionID/browser/page", {
      params: { sessionID: Session.ID },
      success: Schema.Struct({ data: Schema.Array(Browser.Page) }),
      error: errors,
    }).annotateMerge(
      docs(
        "browser.page.list",
        "List browser pages",
        "List open browser tabs with the session that owns each one. Requires the browser permission.",
      ),
    ),
  )
  .add(
    HttpApiEndpoint.post("browser.navigate", "/api/session/:sessionID/browser/navigate", {
      params: { sessionID: Session.ID },
      payload: Browser.NavigateInput,
      success: Browser.Navigated,
      error: errors,
    }).annotateMerge(
      docs(
        "browser.navigate",
        "Navigate browser page",
        "Open a URL in a new tab or navigate an existing tab, and make the session its owner. Requires the browser permission.",
      ),
    ),
  )
  .add(
    HttpApiEndpoint.post("browser.screenshot", "/api/session/:sessionID/browser/screenshot", {
      params: { sessionID: Session.ID },
      payload: Browser.ScreenshotInput,
      success: Browser.Screenshot,
      error: errors,
    }).annotateMerge(
      docs(
        "browser.screenshot",
        "Capture browser page",
        "Capture a PNG of a tab the session owns, or of its latest tab when none is given. Requires the browser permission.",
      ),
    ),
  )
  .annotateMerge(
    OpenApi.annotations({
      title: "browser",
      description: "Session-owned browser bridge routes.",
    }),
  )
