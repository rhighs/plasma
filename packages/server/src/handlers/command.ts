import { Command } from "@supercode/core/command"
import { Effect } from "effect"
import { HttpApiBuilder } from "effect/unstable/httpapi"
import { Api } from "../api"
import { catalogReady, response } from "../location"

export const CommandHandler = HttpApiBuilder.group(Api, "server.command", (handlers) =>
  handlers.handle("command.list", () =>
    catalogReady.pipe(Effect.andThen(response(Command.Service.use((command) => command.list())))),
  ),
)
