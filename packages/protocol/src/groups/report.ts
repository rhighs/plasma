import { Location } from "@supercode/schema/location"
import { Schema } from "effect"
import { HttpApiEndpoint, HttpApiGroup, OpenApi } from "effect/unstable/httpapi"
import { InvalidRequestError, ServiceUnavailableError } from "../errors.js"
import { LocationQuery, locationQueryOpenApi } from "./location.js"

const Text = (max: number) => Schema.String.check(Schema.isMaxLength(max))

export const EnduranceReportInput = Schema.Struct({
  confirm: Schema.Literal(true),
  server: Schema.String.check(Schema.isMinLength(1)),
  board: Schema.String.check(Schema.isMinLength(1)),
  key: Schema.String.check(Schema.isMinLength(8), Schema.isMaxLength(128)),
  title: Text(500).check(Schema.isMinLength(1)),
  expected: Text(20000),
  actual: Text(20000),
  steps: Text(20000),
  evidence: Text(60000),
})

export const EnduranceReportResult = Schema.Struct({
  ref: Schema.String,
  title: Schema.String,
})

export const ReportGroup = HttpApiGroup.make("server.report")
  .add(
    HttpApiEndpoint.post("report.endurance", "/api/report/endurance", {
      query: LocationQuery,
      payload: EnduranceReportInput,
      success: Location.response(EnduranceReportResult),
      error: [InvalidRequestError, ServiceUnavailableError],
    })
      .annotateMerge(locationQueryOpenApi)
      .annotateMerge(
        OpenApi.annotations({
          identifier: "report.endurance",
          summary: "File a report on Endurance",
          description:
            "Create one issue through a configured Endurance MCP server from an explicitly confirmed, server-redacted payload. Retrying with the same key replays the original issue, and the result is returned only after the created issue is read back.",
        }),
      ),
  )
  .annotateMerge(
    OpenApi.annotations({
      title: "report",
      description: "Location-scoped user-confirmed reporting routes.",
    }),
  )
