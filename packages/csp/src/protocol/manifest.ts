import { z } from "zod";
import {
  boundarySchema,
  profileSchema,
  scalarStringSchema,
  nonemptyStringSchema,
} from "./primitives.ts";
import { grantsSchema, serverIdentitySchema } from "./initialize.ts";

export const manifestSchema = z.strictObject({
  manifest_version: z.literal("0.1"),
  server: serverIdentitySchema,
  transport: z.strictObject({
    type: z.literal("stdio"),
    command: nonemptyStringSchema,
    args: z.array(scalarStringSchema),
  }),
  requires: z.strictObject({
    boundaries: z.array(boundarySchema),
    profiles: z.array(profileSchema),
  }),
  requests: z.strictObject({
    ...grantsSchema.shape,
    profiles: z.array(profileSchema),
  }),
});

export type WireManifest = z.infer<typeof manifestSchema>;
