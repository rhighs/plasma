import { z } from "zod";
import {
  boundarySchema,
  profileSchema,
  scalarStringSchema,
  nonemptyStringSchema,
  scopeSchema,
} from "./primitives.ts";
import { grantsSchema, serverIdentitySchema } from "./initialize.ts";
import {
  authGrantTypeSchema,
  authorizationServerSchema,
  authRequiredDataSchema,
} from "./rpc-envelope.ts";

export { authRequiredDataSchema };

export const authMetadataSchema = z.discriminatedUnion("kind", [
  z.strictObject({
    kind: z.literal("oauth2"),
    resource: nonemptyStringSchema,
    authorization_server: authorizationServerSchema,
    scopes: z.array(nonemptyStringSchema),
    grant_types: z.array(authGrantTypeSchema).min(1).optional(),
  }),
  z.strictObject({
    kind: z.literal("api_key"),
    resource: nonemptyStringSchema,
    scopes: z.array(nonemptyStringSchema),
  }),
]);

export const AUTH_REQUIRED_CODE = -32007;

const manifestBodySchema = z.object({
  manifest_version: z.literal("0.1"),
  server: serverIdentitySchema,
  transport: z.object({
    type: z.literal("stdio"),
    command: nonemptyStringSchema,
    args: z.array(scalarStringSchema),
  }),
  requires: z.object({
    boundaries: z.array(boundarySchema),
    profiles: z.array(profileSchema),
  }),
  requests: z.object({
    ...grantsSchema.shape,
    scopes: z.array(scopeSchema),
    profiles: z.array(profileSchema),
    auth: authMetadataSchema.optional(),
  }),
});

export const manifestSchema = manifestBodySchema.refine(
  (manifest) =>
    manifest.requests.auth === undefined ||
    manifest.requests.profiles.includes("auth-v1"),
  {
    message: "auth metadata requires the auth-v1 profile",
    path: ["requests", "auth"],
  },
);

export type WireManifest = z.infer<typeof manifestSchema>;
