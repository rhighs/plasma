import { Effect, Stream } from "effect"
import { makeParser, type Event } from "effect/unstable/encoding/Sse"
import { AIError, InvalidProviderOutputError } from "../schema/index.js"

/** Splits a streamed HTTP body into protocol frames: SSE, AWS event stream, or media lines and documents. */
export interface Definition<Frame> {
  readonly id: string
  readonly frame: (bytes: Stream.Stream<Uint8Array, AIError>) => Stream.Stream<Frame, AIError>
  /** Original wire representation when framing transforms the provider payload. */
  readonly body?: (frame: Frame) => string | undefined
}

/**
 * SSE framing: decodes UTF-8, drops empty events and keepalives, and drops `[DONE]` unless the protocol
 * uses it as its boundary. Decoder failures become `AIError`s.
 */
export const sseFraming = (
  bytes: Stream.Stream<Uint8Array, AIError>,
  events?: ReadonlySet<string>,
  includeDone = false,
): Stream.Stream<string, AIError> =>
  bytes.pipe(
    Stream.decodeText(),
    Stream.mapAccumEffect(
      () => {
        const output: Event[] = []
        return {
          output,
          parser: makeParser((event) => {
            if (event._tag === "Event") output.push(event)
          }),
        }
      },
      (state, chunk) =>
        Effect.gen(function* () {
          const error = state.parser.feed(chunk)
          if (error)
            return yield* new AIError({
              reason: new InvalidProviderOutputError({
                route: "sse",
                message: error.message,
                body: chunk,
                cause: error,
              }),
            })
          return [state, state.output.splice(0)] as const
        }),
    ),
    Stream.filter(
      (event) =>
        (events === undefined || events.has(event.event)) &&
        event.data.length > 0 &&
        // Some OpenAI-compatible proxies serialize an empty flush as a bare
        // `data: null`, between events or after `[DONE]`. No protocol has a
        // null event, so it carries nothing and must not abort the stream.
        event.data !== "null" &&
        // Vertex AI partner models (e.g. `xai/grok-4.6`) send their SSE
        // keepalive comment as `data: : keepalive` while reasoning.
        event.data !== ": keepalive" &&
        (event.data !== "[DONE]" || includeDone || (events !== undefined && event.event !== "message")),
    ),
    Stream.map((event) => event.data),
  )

/** Server-Sent Events framing. Used by every JSON-streaming HTTP provider. */
export const sse: Definition<string> = { id: "sse", frame: sseFraming }

/** Server-Sent Events framing that retains the conventional `[DONE]` sentinel. */
export const sseWithDone: Definition<string> = {
  id: "sse",
  frame: (bytes) => sseFraming(bytes, undefined, true),
}

/** SSE framing restricted to protocol-recognized event names. */
export const sseEvents = (events: ReadonlySet<string>): Definition<string> => ({
  id: "sse",
  frame: (bytes) => sseFraming(bytes, events),
})

export const lines: Definition<string> = {
  id: "lines",
  frame: (bytes) =>
    bytes.pipe(
      Stream.decodeText(),
      Stream.splitLines,
      Stream.filter((line) => line.trim().length > 0),
    ),
}

export const document: Definition<string> = {
  id: "document",
  frame: (bytes) => Stream.fromEffect(Stream.mkString(bytes.pipe(Stream.decodeText()))),
}

export * as Framing from "./framing.js"
