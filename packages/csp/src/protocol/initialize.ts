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

export const serverIdentitySchema = z.strictObject({
  id: idSchema,
  name: scalarStringSchema,
});

export const limitsSchema = z.strictObject({
  max_frame_bytes: positiveCounterSchema,
  max_inflight_resolves: positiveCounterSchema,
});

export const grantsSchema = z.strictObject({
  events: z.array(eventTypeSchema),
  input_fields: z.array(inputFieldSchema),
  scopes: z.array(scopeSchema),
});

export const capabilitiesSchema = z.strictObject({
  boundaries: z.array(boundarySchema),
  profiles: z.array(profileSchema),
  residency: z.enum(["removable", "append_only", "unknown"]),
});

export const initializeParamsSchema = z.strictObject({
  versions: z.array(nonemptyStringSchema).min(1),
  installation_id: idSchema,
  connection_id: idSchema,
  host: z.strictObject({
    name: scalarStringSchema,
    version: scalarStringSchema,
  }),
  capabilities: capabilitiesSchema,
  grants: grantsSchema,
  limits: limitsSchema,
});

export const initializeResultSchema = z.strictObject({
  version: nonemptyStringSchema,
  server: serverIdentitySchema,
  accepted: z.strictObject({
    ...grantsSchema.shape,
    boundaries: z.array(boundarySchema),
    profiles: z.array(profileSchema),
  }),
  limits: limitsSchema,
});

export type WireInitializeParams = z.infer<typeof initializeParamsSchema>;

export type WireInitializeResult = z.infer<typeof initializeResultSchema>;

export type WireGrants = z.infer<typeof grantsSchema>;

export type WireLimits = z.infer<typeof limitsSchema>;
