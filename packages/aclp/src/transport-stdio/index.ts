export { connectProcess, ProcessStartError } from "./connect-process.ts";
export type { ProcessOptions } from "./connect-process.ts";
export { serveStreams, serveStdio, within } from "./serve-streams.ts";
export type {
  DrainOptions,
  MessageTransport,
  TransportClosure,
  TransportLimits,
  ClosureReason,
  StreamOptions,
} from "./serve-streams.ts";
export type { SendResult } from "./frame-writer.ts";
