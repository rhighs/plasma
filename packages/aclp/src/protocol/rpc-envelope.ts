import { z } from "zod";
import {
  idSchema,
  jsonValueSchema,
  nonemptyStringSchema,
  scalarStringSchema,
} from "./primitives.ts";

export const authorizationServerSchema = z.url().refine((value) => {
  const url = new URL(value);
  return (
    url.protocol === "https:" ||
    (url.protocol === "http:" &&
      ["localhost", "127.0.0.1", "[::1]"].includes(url.hostname))
  );
}, "authorization_server must be https, or http on a loopback host");

export const authGrantTypeSchema = z.enum([
  "authorization_code",
  "urn:ietf:params:oauth:grant-type:device_code",
  "client_credentials",
]);

export const authRequiredDataSchema = z.discriminatedUnion("kind", [
  z.strictObject({
    reason: z.literal("auth_required"),
    kind: z.literal("oauth2"),
    resource: nonemptyStringSchema,
    authorization_server: authorizationServerSchema,
    grant_types: z.array(authGrantTypeSchema).min(1),
    scopes: z.array(nonemptyStringSchema),
  }),
  z.strictObject({
    reason: z.literal("auth_required"),
    kind: z.literal("api_key"),
    resource: nonemptyStringSchema,
    scopes: z.array(nonemptyStringSchema),
  }),
]);

export const rpcErrorSchema = z.strictObject({
  code: z
    .number()
    .int()
    .min(Number.MIN_SAFE_INTEGER)
    .max(Number.MAX_SAFE_INTEGER),
  message: scalarStringSchema,
  data: z
    .union([
      z.strictObject({ reason: scalarStringSchema }),
      authRequiredDataSchema,
    ])
    .optional(),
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
