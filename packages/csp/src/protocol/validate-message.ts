import { z } from "zod";
import {
  initializeParamsSchema,
  initializeResultSchema,
} from "./initialize.ts";
import { resolveParamsSchema, resolveResultSchema } from "./resolve.ts";
import { eventParamsSchema } from "./event.ts";
import { changeParamsSchema, cancelParamsSchema } from "./change.ts";
import { receiptParamsSchema } from "./receipt.ts";
import { envelopeSchema, type RpcEnvelope } from "./rpc-envelope.ts";

export const methodParamsSchemas = {
  initialize: initializeParamsSchema,
  "context/resolve": resolveParamsSchema,
  "events/notify": eventParamsSchema,
  "context/changed": changeParamsSchema,
  "$/cancelRequest": cancelParamsSchema,
  "context/receipt": receiptParamsSchema,
};

export type Method = keyof typeof methodParamsSchemas;

export const knownMessageSchema = z.union([
  z.strictObject({
    method: z.literal("initialize"),
    params: initializeParamsSchema,
  }),
  z.strictObject({
    method: z.literal("context/resolve"),
    params: resolveParamsSchema,
  }),
  z.strictObject({
    method: z.literal("events/notify"),
    params: eventParamsSchema,
  }),
  z.strictObject({
    method: z.literal("context/changed"),
    params: changeParamsSchema,
  }),
  z.strictObject({
    method: z.literal("$/cancelRequest"),
    params: cancelParamsSchema,
  }),
  z.strictObject({
    method: z.literal("context/receipt"),
    params: receiptParamsSchema,
  }),
]);

export type KnownMessage = z.infer<typeof knownMessageSchema>;

export type MessageValidation =
  | { kind: "valid"; message: KnownMessage; id?: string }
  | { kind: "response"; message: RpcEnvelope }
  | { kind: "reject"; id: string; code: -32601 | -32602 }
  | { kind: "ignore"; diagnostic?: "invalid_notification" }
  | { kind: "close"; reason: "invalid_envelope" | "invalid_change" };

export function validateMessage(raw: unknown): MessageValidation {
  const envelope = envelopeSchema.safeParse(raw);

  if (!envelope.success) {
    return { kind: "close", reason: "invalid_envelope" };
  }

  const message = envelope.data;

  if (!("method" in message)) {
    return { kind: "response", message };
  }

  const isRequest = "id" in message;
  const known = Object.hasOwn(methodParamsSchemas, message.method);

  if (!known) {
    return isRequest
      ? { kind: "reject", id: message.id, code: -32601 }
      : { kind: "ignore" };
  }

  const wantsRequest =
    message.method === "initialize" || message.method === "context/resolve";
  const parsed = knownMessageSchema.safeParse({
    method: message.method,
    params: message.params,
  });

  if (!parsed.success || isRequest !== wantsRequest) {
    if (isRequest) {
      return { kind: "reject", id: message.id, code: -32602 };
    }

    return message.method === "context/changed"
      ? { kind: "close", reason: "invalid_change" }
      : { kind: "ignore", diagnostic: "invalid_notification" };
  }

  return {
    kind: "valid",
    message: parsed.data,
    ...(isRequest ? { id: message.id } : {}),
  };
}

export const resultSchemas = {
  initialize: initializeResultSchema,
  "context/resolve": resolveResultSchema,
};
