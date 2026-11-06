import type {
  InitializeParams,
  InitializeResult,
  ResolveInput,
} from "./application.ts";
import type { Scope } from "./primitives.ts";
import type { WireEvent } from "./event.ts";
import type { WireResolveParams } from "./resolve.ts";

export interface NegotiatedConnection {
  readonly connectionId: string;
  readonly installationId: string;
  readonly version: string;
  readonly server: InitializeResult["server"];
  readonly profiles: InitializeResult["profiles"];
  readonly boundaries: InitializeParams["capabilities"]["boundaries"];
  readonly grants: InitializeParams["grants"];
  readonly limits: InitializeResult["limits"];
  readonly residency: InitializeParams["capabilities"]["residency"];
}

export function sameScope(a: Scope, b: Scope): boolean {
  return a.kind === b.kind && a.id === b.id;
}

export function resolveAuthorized(
  request: WireResolveParams,
  connection: NegotiatedConnection,
): boolean {
  return (
    request.connection_id === connection.connectionId &&
    connection.boundaries.includes(request.boundary) &&
    connection.grants.scopes.some((s) => sameScope(s, request.scope)) &&
    (request.scope.kind !== "session" ||
      request.scope.id === request.session_id) &&
    Object.keys(request.input).every((k) =>
      connection.grants.inputFields.some((f) => f === k),
    ) &&
    request.truncations.every((t) =>
      connection.grants.inputFields.includes(t.field),
    )
  );
}

export function eventAuthorized(
  event: WireEvent,
  connection: NegotiatedConnection,
  binding?: Scope,
): boolean {
  return (
    connection.profiles.includes("events-v1") &&
    connection.grants.events.includes(event.type) &&
    connection.grants.scopes.some((s) =>
      s.kind === "session"
        ? s.id === event.session_id
        : binding !== undefined && sameScope(s, binding),
    ) &&
    Object.keys(event.data).every(
      (k) =>
        (k === "outcome" && event.type === "tool.completed") ||
        connection.grants.inputFields.some((f) => f === k),
    ) &&
    event.truncations.every((t) =>
      connection.grants.inputFields.includes(t.field),
    )
  );
}

export function itemScopeAuthorized(
  scope: Scope,
  request: ResolveInput,
): boolean {
  return (
    sameScope(scope, request.scope) ||
    (scope.kind === "session" && scope.id === request.sessionId)
  );
}

export function canonicalValue(value: unknown): string {
  if (Array.isArray(value)) {
    return "[" + value.map(canonicalValue).join(",") + "]";
  }

  if (value !== null && typeof value === "object") {
    return (
      "{" +
      Object.entries(value)
        .sort(([a], [b]) => (a < b ? -1 : a > b ? 1 : 0))
        .map(([k, v]) => JSON.stringify(k) + ":" + canonicalValue(v))
        .join(",") +
      "}"
    );
  }

  return JSON.stringify(value) ?? "null";
}
