export * as Browser from "./browser.js"

import { readFile } from "node:fs/promises"
import os from "node:os"
import path from "node:path"
import { Browser } from "@supercode/schema/browser"
import { makeGlobalNode } from "@supercode/util/effect/app-node"
import { Context, Effect, Layer, Schema } from "effect"
import type { SessionSchema } from "./session/schema.js"

export class UnavailableError extends Schema.TaggedError<UnavailableError>()("Browser.UnavailableError", {
  message: Schema.String,
}) {}

export class TabNotFoundError extends Schema.TaggedError<TabNotFoundError>()("Browser.TabNotFoundError", {
  tabId: Schema.Int,
}) {}

export class TabOwnedError extends Schema.TaggedError<TabOwnedError>()("Browser.TabOwnedError", {
  tabId: Schema.Int,
  owner: Schema.String,
}) {}

export class NoTabError extends Schema.TaggedError<NoTabError>()("Browser.NoTabError", {}) {}

export interface Interface {
  readonly status: Effect.Effect<Browser.Status>
  readonly pages: Effect.Effect<Browser.Page[], UnavailableError>
  readonly navigate: (
    sessionID: SessionSchema.ID,
    input: Browser.NavigateInput,
  ) => Effect.Effect<Browser.Navigated, UnavailableError | TabNotFoundError | TabOwnedError>
  readonly screenshot: (
    sessionID: SessionSchema.ID,
    input: Browser.ScreenshotInput,
  ) => Effect.Effect<Browser.Screenshot, UnavailableError | TabNotFoundError | TabOwnedError | NoTabError>
}

export class Service extends Context.Service<Service, Interface>()("@supercode/Browser") {}

const REQUIRED = ["page.navigate", "page.screenshot"]
const TIMEOUT_MS = 30_000

const OwnerRecord = Schema.Struct({ port: Schema.Int, controlToken: Schema.String })
const Envelope = Schema.Struct({
  ok: Schema.Boolean,
  result: Schema.Unknown.pipe(Schema.optional),
  error: Schema.String.pipe(Schema.optional),
})
const BridgeStatus = Schema.Struct({
  connected: Schema.Boolean,
  paired: Schema.Boolean,
  extension: Schema.Struct({
    version: Schema.String.pipe(Schema.optional),
    browser: Schema.String.pipe(Schema.optional),
    capabilities: Schema.Array(Schema.String).pipe(Schema.optional),
  }).pipe(Schema.optional),
})
const Tab = Schema.Struct({
  id: Schema.Int.pipe(Schema.optional),
  title: Schema.String.pipe(Schema.optional),
  url: Schema.String.pipe(Schema.optional),
  active: Schema.Boolean.pipe(Schema.optional),
})
const Opened = Schema.Struct({ id: Schema.Int, url: Schema.String.pipe(Schema.optional) })
const Loaded = Schema.Struct({ url: Schema.String.pipe(Schema.optional), loaded: Schema.Boolean.pipe(Schema.optional) })
const Captured = Schema.Struct({ data: Schema.String })

const decodeOwner = Schema.decodeUnknownOption(Schema.fromJsonString(OwnerRecord))
const decodeEnvelope = Schema.decodeUnknownEffect(Envelope)
const decodeStatus = Schema.decodeUnknownEffect(BridgeStatus)
const decodeTabs = Schema.decodeUnknownEffect(Schema.Array(Tab))
const decodeOpened = Schema.decodeUnknownEffect(Opened)
const decodeLoaded = Schema.decodeUnknownEffect(Loaded)
const decodeCaptured = Schema.decodeUnknownEffect(Captured)

const stateFile = () =>
  process.env.SUPERCODE_BROWSER_STATE_FILE ||
  path.join(os.homedir(), ".local", "share", "supercode", "browser-bridge-owner.json")

const unavailable = (message: string) => new UnavailableError({ message })

const layer = Layer.sync(Service, () => {
  const owners = new Map<number, SessionSchema.ID>()
  const current = new Map<SessionSchema.ID, number>()

  const rpc = Effect.fnUntraced(function* (body: unknown) {
    const raw = yield* Effect.promise(() => readFile(stateFile(), "utf8").catch(() => ""))
    const owner = decodeOwner(raw)
    if (owner._tag === "None") return yield* unavailable("The browser bridge is not running")
    const res = yield* Effect.tryPromise({
      try: () =>
        fetch(`http://127.0.0.1:${owner.value.port}/rpc`, {
          method: "POST",
          headers: { "content-type": "application/json", authorization: `Bearer ${owner.value.controlToken}` },
          body: JSON.stringify(body),
          signal: AbortSignal.timeout(TIMEOUT_MS),
        }).then(async (res) => ({ status: res.status, body: await res.json().catch(() => undefined) })),
      catch: () => unavailable("The browser bridge is unreachable"),
    })
    const env = yield* decodeEnvelope(res.body).pipe(
      Effect.mapError(() => unavailable(`The browser bridge responded ${res.status}`)),
    )
    if (!env.ok) return yield* unavailable(env.error ?? "The browser bridge failed")
    return env.result
  })

  const request = (method: string, params?: unknown) => rpc({ op: "request", method, params })

  const invalid = (what: string) => () => unavailable(`The browser bridge returned an invalid ${what}`)

  const tabs = Effect.fnUntraced(function* () {
    const list = yield* request("tabs.list").pipe(
      Effect.flatMap((raw) => decodeTabs(raw).pipe(Effect.mapError(invalid("tab list")))),
    )
    const open = list.flatMap((tab) => (tab.id === undefined ? [] : [{ ...tab, id: tab.id }]))
    const ids = new Set(open.map((tab) => tab.id))
    owners.forEach((_, id) => ids.has(id) || owners.delete(id))
    current.forEach((id, session) => ids.has(id) || current.delete(session))
    return open
  })

  const check = Effect.fnUntraced(function* (sessionID: SessionSchema.ID, tabId: number) {
    const found = (yield* tabs()).some((tab) => tab.id === tabId)
    if (!found) return yield* new TabNotFoundError({ tabId })
    const owner = owners.get(tabId)
    if (owner && owner !== sessionID) return yield* new TabOwnedError({ tabId, owner })
  })

  const claim = (sessionID: SessionSchema.ID, tabId: number) => {
    owners.set(tabId, sessionID)
    current.set(sessionID, tabId)
  }

  return Service.of({
    status: rpc({ op: "status" }).pipe(
      Effect.flatMap((raw) => decodeStatus(raw)),
      Effect.map(
        (res): Browser.Status => ({
          available: true,
          connected: res.connected,
          paired: res.paired,
          stale: res.connected && REQUIRED.some((cap) => !res.extension?.capabilities?.includes(cap)),
          ...(res.extension
            ? {
                extension: {
                  ...(res.extension.version ? { version: res.extension.version } : {}),
                  ...(res.extension.browser ? { browser: res.extension.browser } : {}),
                },
              }
            : {}),
        }),
      ),
      Effect.catch((err) =>
        Effect.succeed<Browser.Status>({
          available: false,
          connected: false,
          paired: false,
          stale: false,
          ...(err instanceof UnavailableError ? { error: err.message } : {}),
        }),
      ),
    ),
    pages: tabs().pipe(
      Effect.map((list) =>
        list.map(
          (tab): Browser.Page => ({
            id: tab.id,
            active: tab.active === true,
            ...(tab.title === undefined ? {} : { title: tab.title }),
            ...(tab.url === undefined ? {} : { url: tab.url }),
            ...(owners.has(tab.id) ? { owner: owners.get(tab.id) } : {}),
          }),
        ),
      ),
    ),
    navigate: Effect.fn("Browser.navigate")(function* (sessionID, input) {
      if (input.tabId === undefined) {
        const opened = yield* request("tabs.open", { url: input.url }).pipe(
          Effect.flatMap((raw) => decodeOpened(raw).pipe(Effect.mapError(invalid("tab")))),
        )
        claim(sessionID, opened.id)
        return { tabId: opened.id, url: opened.url ?? input.url, loaded: true }
      }
      yield* check(sessionID, input.tabId)
      const res = yield* request("page.navigate", { tabId: input.tabId, url: input.url }).pipe(
        Effect.flatMap((raw) => decodeLoaded(raw).pipe(Effect.mapError(invalid("navigation")))),
      )
      claim(sessionID, input.tabId)
      return { tabId: input.tabId, url: res.url ?? input.url, loaded: res.loaded !== false }
    }),
    screenshot: Effect.fn("Browser.screenshot")(function* (sessionID, input) {
      const tabId = input.tabId ?? current.get(sessionID)
      if (tabId === undefined) return yield* new NoTabError()
      yield* check(sessionID, tabId)
      const res = yield* request("page.screenshot", { tabId }).pipe(
        Effect.flatMap((raw) => decodeCaptured(raw).pipe(Effect.mapError(invalid("screenshot")))),
      )
      claim(sessionID, tabId)
      return { tabId, mime: "image/png" as const, data: res.data }
    }),
  })
})

export const node = makeGlobalNode({ service: Service, layer, deps: [] })
