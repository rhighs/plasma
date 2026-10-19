export * as Browser from "./browser.js"

import { Schema } from "effect"
import { optional } from "./schema.js"
import { SessionID } from "./session-id.js"

export const Extension = Schema.Struct({
  version: optional(Schema.String),
  browser: optional(Schema.String),
}).annotate({ identifier: "Browser.Extension" })
export type Extension = typeof Extension.Type

export const Status = Schema.Struct({
  available: Schema.Boolean,
  connected: Schema.Boolean,
  paired: Schema.Boolean,
  stale: Schema.Boolean,
  extension: optional(Extension),
  error: optional(Schema.String),
}).annotate({ identifier: "Browser.Status" })
export type Status = typeof Status.Type

export const Page = Schema.Struct({
  id: Schema.Int,
  title: optional(Schema.String),
  url: optional(Schema.String),
  active: Schema.Boolean,
  owner: optional(SessionID),
}).annotate({ identifier: "Browser.Page" })
export type Page = typeof Page.Type

export const NavigateInput = Schema.Struct({
  url: Schema.String,
  tabId: optional(Schema.Int),
}).annotate({ identifier: "Browser.NavigateInput" })
export type NavigateInput = typeof NavigateInput.Type

export const Navigated = Schema.Struct({
  tabId: Schema.Int,
  url: Schema.String,
  loaded: Schema.Boolean,
}).annotate({ identifier: "Browser.Navigated" })
export type Navigated = typeof Navigated.Type

export const ScreenshotInput = Schema.Struct({
  tabId: optional(Schema.Int),
}).annotate({ identifier: "Browser.ScreenshotInput" })
export type ScreenshotInput = typeof ScreenshotInput.Type

export const Screenshot = Schema.Struct({
  tabId: Schema.Int,
  mime: Schema.Literal("image/png"),
  data: Schema.String.annotate({ description: "Base64-encoded PNG" }),
}).annotate({ identifier: "Browser.Screenshot" })
export type Screenshot = typeof Screenshot.Type
