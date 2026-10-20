import { EnduranceReport } from "@supercode/core/endurance-report"
import { Mcp } from "@supercode/core/mcp/index"
import { InvalidRequestError, ServiceUnavailableError } from "@supercode/protocol/errors"
import { Effect } from "effect"
import { HttpApiBuilder } from "effect/unstable/httpapi"
import { Api } from "../api"
import { response } from "../location"

export const ReportHandler = HttpApiBuilder.group(Api, "server.report", (handlers) =>
  Effect.gen(function* () {
    return handlers.handle(
      "report.endurance",
      Effect.fn("server.report.endurance")(function* (request) {
        const mcp = yield* Mcp.Service
        return yield* response(
          EnduranceReport.file(mcp, request.payload).pipe(
            Effect.catchTags({
              "MCP.NotFoundError": (error) =>
                new InvalidRequestError({
                  message: `Endurance server not found: ${error.server}`,
                  kind: "report_server_not_found",
                  field: "server",
                }),
              "MCP.ToolCallError": (error) =>
                new ServiceUnavailableError({ message: "Endurance is unavailable", service: error.server }),
              "EnduranceReport.Unverified": (error) =>
                new ServiceUnavailableError({ message: error.message, service: request.payload.server }),
            }),
          ),
        )
      }),
    )
  }),
)
