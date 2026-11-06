import { z } from "zod";
import {
  boundarySchema,
  eventTypeSchema,
  idSchema,
  inputFieldSchema,
  nonemptyStringSchema,
  positiveCounterSchema,
  profileSchema,
  scalarStringSchema,
  scopeSchema,
} from "./primitives.ts";

export const serverIdentitySchema = z.object({
  id: idSchema,
  name: scalarStringSchema,
});

export const limitsSchema = z.object({
  max_frame_bytes: positiveCounterSchema,
  max_inflight_resolves: positiveCounterSchema,
});

export const grantsSchema = z.strictObject({
  events: z.array(eventTypeSchema),
  input_fields: z.array(inputFieldSchema),
  scopes: z.array(z.strictObject(scopeSchema.shape)),
});

export const capabilitiesSchema = z.object({
  boundaries: z.array(boundarySchema),
  profiles: z.array(profileSchema),
  residency: z.enum(["removable", "append_only", "unknown"]),
});

export const authTokenSchema = z.strictObject({
  token_type: z.literal("Bearer"),
  access_token: nonemptyStringSchema,
});

export const initializeParamsSchema = z
  .object({
    versions: z.array(nonemptyStringSchema).min(1),
    installation_id: idSchema,
    connection_id: idSchema,
    host: z.object({
      name: scalarStringSchema,
      version: scalarStringSchema,
    }),
    capabilities: capabilitiesSchema,
    grants: grantsSchema,
    limits: limitsSchema,
    auth: authTokenSchema.optional(),
  })
  .refine(
    (params) =>
      params.auth === undefined ||
      params.capabilities.profiles.includes("auth-v1"),
    {
      message: "auth requires the auth-v1 profile",
      path: ["auth"],
    },
  );

export const initializeResultSchema = z.object({
  version: nonemptyStringSchema,
  server: serverIdentitySchema,
  profiles: z.array(profileSchema),
  limits: limitsSchema,
});

export type WireInitializeParams = z.infer<typeof initializeParamsSchema>;

export type WireInitializeResult = z.infer<typeof initializeResultSchema>;

export type WireGrants = z.infer<typeof grantsSchema>;

export type WireLimits = z.infer<typeof limitsSchema>;
