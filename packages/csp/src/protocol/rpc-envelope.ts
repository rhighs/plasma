import { z } from "zod";
import { idSchema, jsonValueSchema, scalarStringSchema } from "./primitives.ts";

export const rpcErrorSchema = z.strictObject({
  code: z
    .number()
    .int()
    .min(Number.MIN_SAFE_INTEGER)
    .max(Number.MAX_SAFE_INTEGER),
  message: scalarStringSchema,
  data: z.strictObject({ reason: scalarStringSchema }).optional(),
});

export const requestSchema = z.strictObject({
  jsonrpc: z.literal("2.0"),
  id: idSchema,
  method: scalarStringSchema,
  params: jsonValueSchema.optional(),
});

export const notificationSchema = z.strictObject({
  jsonrpc: z.literal("2.0"),
  method: scalarStringSchema,
  params: jsonValueSchema.optional(),
});

export const successResponseSchema = z.strictObject({
  jsonrpc: z.literal("2.0"),
  id: idSchema,
  result: jsonValueSchema,
});

export const errorResponseSchema = z.strictObject({
  jsonrpc: z.literal("2.0"),
  id: idSchema.nullable(),
  error: rpcErrorSchema,
});

export const envelopeSchema = z.union([
  requestSchema,
  notificationSchema,
  successResponseSchema,
  errorResponseSchema,
]);

export type RpcEnvelope = z.infer<typeof envelopeSchema>;

export type RpcError = z.infer<typeof rpcErrorSchema>;

export type RpcRequest = z.infer<typeof requestSchema>;

export type RpcNotification = z.infer<typeof notificationSchema>;

export type RpcErrorResponse = z.infer<typeof errorResponseSchema>;

export function errorResponse(
  id: string | null,
  code: number,
  message: string,
): RpcErrorResponse {
  return errorResponseSchema.parse({
    jsonrpc: "2.0",
    id,
    error: { code, message },
  });
}
