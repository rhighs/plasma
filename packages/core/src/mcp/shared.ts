export * as McpShared from "./shared.js"

import { Context, Deferred, Effect, Exit, FiberSet, Fiber, Layer, Scope, Stream } from "effect"
import { makeGlobalNode } from "@supercode/util/effect/app-node"
import { Global } from "@supercode/util/global"
import { Bus } from "../bus.js"
import { Credential } from "../credential.js"
import type { Integration } from "../integration.js"
import type { McpClient } from "./client.js"

/** What one borrowing location contributes to a shared connection. */
export interface Borrower {
  /** Advertised to the server as one of its roots while the location borrows the connection. */
  readonly directory: string
  readonly elicitation: McpClient.ElicitationHandler
}

/** Wiring a shared connection is opened with in place of a single location's. */
export interface Binding {
  /** Global servers belong to no project, so they run from the home directory. */
  readonly directory: string
  readonly roots: () => ReadonlyArray<string>
  readonly elicitation: McpClient.ElicitationHandler
}

export interface Interface {
  /**
   * Borrows the connection for `key` in the calling scope, opening it only when none is live or
   * starting. The server stops when the last borrowing scope closes.
   */
  readonly connect: (input: {
    readonly key: string
    readonly integrationID?: Integration.ID
    readonly borrower: Borrower
    readonly open: (binding: Binding) => Effect.Effect<McpClient.Connection, Error, Scope.Scope>
  }) => Effect.Effect<McpClient.Connection, Error, Scope.Scope>
  /** Starts a fresh connection for `key` and asks every borrower of the live one to move to it. */
  readonly restart: (key: string) => Effect.Effect<void>
}

export class Service extends Context.Service<Service, Interface>()("@supercode/MCP/Shared") {}

type View = {
  readonly borrower: Borrower
  close?: () => void
  expired?: () => void
  tools?: () => void
  prompts?: () => void
  resources?: () => void
}

type Slot = {
  readonly scope: Scope.Closeable
  readonly connection: Deferred.Deferred<McpClient.Connection, Error>
  readonly views: Set<View>
  readonly integrationID?: Integration.ID
  opening?: Fiber.Fiber<void>
  live?: McpClient.Connection
  // Roots last served to the server, until it is told they changed.
  advertised?: string
}

/**
 * Process-global owner of MCP servers defined in global config. Every location that resolves such a
 * server to the same name and configuration borrows one connection, so a global stdio server runs
 * once per process instead of once per loaded directory. Project servers stay Location-owned.
 */
export const layer = Layer.effect(
  Service,
  Effect.gen(function* () {
    const global = yield* Global.Service
    const bus = yield* Bus.Service
    const root = yield* Effect.scope
    // Forked first so it closes last, concurrently for every server, after in-flight opens stop.
    const processes = yield* Scope.fork(root, "parallel")
    const fork = yield* FiberSet.makeRuntime<never, void, never>()
    const slots = new Map<string, Slot>()

    const roots = (slot: Slot) =>
      Array.from(new Set(Array.from(slot.views, (view) => view.borrower.directory))).toSorted()

    // Legacy servers ask for roots once initialized; tell them when a borrower changes the answer.
    const syncRoots = (slot: Slot) => {
      if (!slot.live || slot.advertised === undefined || slot.advertised === roots(slot).join("\n")) return
      slot.advertised = undefined
      fork(slot.live.rootsChanged())
    }

    // New borrowers get a fresh connection while current ones are told to move off this one.
    const replace = (key: string, slot: Slot, event: "close" | "expired") => {
      if (slots.get(key) === slot) slots.delete(key)
      slot.views.forEach((view) => view[event]?.())
    }

    const watch = (key: string, slot: Slot, connection: McpClient.Connection) => {
      slot.live = connection
      connection.onClose(() => replace(key, slot, "close"))
      connection.onSessionExpired(() => replace(key, slot, "expired"))
      connection.onToolsChanged(() => slot.views.forEach((view) => view.tools?.()))
      connection.onPromptsChanged(() => slot.views.forEach((view) => view.prompts?.()))
      connection.onResourcesChanged(() => slot.views.forEach((view) => view.resources?.()))
      syncRoots(slot)
    }

    const start = (key: string, input: Parameters<Interface["connect"]>[0]) => {
      const slot: Slot = {
        scope: Scope.forkUnsafe(processes),
        connection: Deferred.makeUnsafe(),
        views: new Set(),
        integrationID: input.integrationID,
      }
      slots.set(key, slot)
      const binding: Binding = {
        directory: global.home,
        roots: () => {
          const current = roots(slot)
          slot.advertised = current.join("\n")
          return current
        },
        elicitation: {
          // The server cannot say which location asked, so the most recent borrower's user answers.
          create: (request) =>
            Array.from(slot.views).at(-1)?.borrower.elicitation.create(request) ?? Effect.succeed({ action: "cancel" }),
          // Only the borrower that opened the form recognizes its completion.
          complete: (request) =>
            Effect.forEach(slot.views, (view) => view.borrower.elicitation.complete(request), { discard: true }),
        },
      }
      slot.opening = fork(
        input.open(binding).pipe(
          Scope.provide(slot.scope),
          Effect.exit,
          Effect.flatMap((exit) =>
            Effect.gen(function* () {
              slot.opening = undefined
              if (Exit.isSuccess(exit)) watch(key, slot, exit.value)
              if (Exit.isFailure(exit)) {
                // A failed start is never reused; the next borrower tries again.
                if (slots.get(key) === slot) slots.delete(key)
                yield* Scope.close(slot.scope, Exit.void)
              }
              yield* Deferred.done(slot.connection, exit)
            }),
          ),
        ),
      )
      return slot
    }

    const release = (key: string, slot: Slot, view: View) =>
      Effect.suspend(() => {
        slot.views.delete(view)
        if (slot.views.size > 0) return Effect.sync(() => syncRoots(slot))
        if (slots.get(key) === slot) slots.delete(key)
        return (slot.opening ? Fiber.interrupt(slot.opening) : Effect.void).pipe(
          Effect.andThen(Scope.close(slot.scope, Exit.void)),
        )
      })

    fork(
      bus.subscribe(Credential.Event.Switched).pipe(
        Stream.runForEach((event) =>
          Effect.sync(() => {
            for (const [key, slot] of slots)
              if (slot.live && slot.integrationID === event.data.integrationID) replace(key, slot, "expired")
          }),
        ),
      ),
    )

    return Service.of({
      connect: (input) =>
        Effect.uninterruptibleMask((restore) =>
          Effect.gen(function* () {
            const slot = slots.get(input.key) ?? start(input.key, input)
            const view: View = { borrower: input.borrower }
            slot.views.add(view)
            yield* Effect.addFinalizer(() => release(input.key, slot, view))
            syncRoots(slot)
            const connection = yield* restore(Deferred.await(slot.connection))
            return {
              ...connection,
              onClose: (callback) => {
                view.close = callback
              },
              onSessionExpired: (callback) => {
                view.expired = callback
              },
              onToolsChanged: (callback) => {
                view.tools = callback
              },
              onPromptsChanged: (callback) => {
                view.prompts = callback
              },
              onResourcesChanged: (callback) => {
                view.resources = callback
              },
            } satisfies McpClient.Connection
          }),
        ),
      restart: (key) =>
        Effect.sync(() => {
          const slot = slots.get(key)
          if (slot?.live) replace(key, slot, "expired")
        }),
    })
  }),
)

export const node = makeGlobalNode({ service: Service, layer, deps: [Global.node, Bus.node] })
