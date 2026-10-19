import { Browser } from "@supercode/core/browser"
import { Instance } from "@supercode/core/instance/service"
import { Permission } from "@supercode/core/permission"
import { Session } from "@supercode/core/session"
import { ConflictError, ForbiddenError, InvalidRequestError, ServiceUnavailableError } from "@supercode/protocol/errors"
import { Effect } from "effect"
import { HttpApiBuilder } from "effect/unstable/httpapi"
import { Api } from "../api"
import { missingSession } from "./session-error"

export const BrowserHandler = HttpApiBuilder.group(Api, "server.browser", (handlers) =>
  Effect.gen(function* () {
    const sessions = yield* Session.Service
    const instances = yield* Instance.Service
    const browser = yield* Browser.Service

    const guard = Effect.fnUntraced(function* (sessionID: Session.ID, resource: string) {
      const session = yield* sessions.get(sessionID).pipe(Effect.catchTag("Session.NotFoundError", missingSession))
      yield* Permission.Service.use((permission) =>
        permission.assert({ sessionID, action: "browser", resources: [resource] }),
      ).pipe(
        instances.provide(session),
        Effect.catchTags({
          "Session.NotFoundError": missingSession,
          "Permission.BlockedError": (err) => new ForbiddenError({ message: err.message }),
          "Permission.CorrectedError": (err) => new ForbiddenError({ message: err.message }),
        }),
        Effect.catchDefect((defect) =>
          defect instanceof Permission.DeclinedError
            ? Effect.fail(new ForbiddenError({ message: "The browser request was declined" }))
            : Effect.die(defect),
        ),
      )
    })

    const bridge = <A, R>(
      effect: Effect.Effect<
        A,
        Browser.UnavailableError | Browser.TabNotFoundError | Browser.TabOwnedError | Browser.NoTabError,
        R
      >,
    ) =>
      effect.pipe(
        Effect.catchTags({
          "Browser.UnavailableError": (err) =>
            new ServiceUnavailableError({ message: err.message, service: "browser" }),
          "Browser.TabNotFoundError": (err) =>
            new InvalidRequestError({
              message: `Browser tab not found: ${err.tabId}`,
              kind: "browser_tab_not_found",
              field: "tabId",
            }),
          "Browser.NoTabError": () =>
            new InvalidRequestError({
              message: "The session has no browser tab; navigate first or pass a tab",
              kind: "browser_no_tab",
              field: "tabId",
            }),
          "Browser.TabOwnedError": (err) =>
            new ConflictError({
              message: `Browser tab ${err.tabId} belongs to session ${err.owner}`,
              resource: String(err.tabId),
            }),
        }),
      )

    return handlers
      .handle("browser.status", () => browser.status)
      .handle("browser.page.list", (ctx) =>
        guard(ctx.params.sessionID, "page.list").pipe(
          Effect.andThen(bridge(browser.pages)),
          Effect.map((data) => ({ data })),
        ),
      )
      .handle("browser.navigate", (ctx) =>
        guard(ctx.params.sessionID, ctx.payload.url).pipe(
          Effect.andThen(bridge(browser.navigate(ctx.params.sessionID, ctx.payload))),
        ),
      )
      .handle("browser.screenshot", (ctx) =>
        guard(ctx.params.sessionID, "page.screenshot").pipe(
          Effect.andThen(bridge(browser.screenshot(ctx.params.sessionID, ctx.payload))),
        ),
      )
  }),
)
