import { authRequiredDataSchema } from "../protocol/index.ts";
import type { AuthRequirement } from "./client-contract.ts";

export function authRequirementOf(data: unknown): AuthRequirement | undefined {
  const parsed = authRequiredDataSchema.safeParse(data);
  if (!parsed.success) {
    return undefined;
  }
  const value = parsed.data;
  if (value.kind === "api_key") {
    return { kind: "api_key", resource: value.resource, scopes: value.scopes };
  }
  return {
    kind: "oauth2",
    resource: value.resource,
    authorizationServer: value.authorization_server,
    grantTypes: value.grant_types,
    scopes: value.scopes,
  };
}
