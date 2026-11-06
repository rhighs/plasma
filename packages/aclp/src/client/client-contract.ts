import type {
  ContextChange,
  ContextItem,
  ContextReceipt,
  HostEvent,
  InitializeParams,
  Manifest,
  NegotiatedConnection,
  ResolveInput,
  Scope,
} from "../protocol/index.ts";

export type AuthRequirement =
  | {
      readonly kind: "oauth2";
      readonly resource: string;
      readonly authorizationServer: string;
      readonly grantTypes: readonly string[];
      readonly scopes: readonly string[];
    }
  | {
      readonly kind: "api_key";
      readonly resource: string;
      readonly scopes: readonly string[];
    };

export type ContextFailure =
  | { readonly kind: "timeout" | "cancelled" | "stale" }
  | { readonly kind: "auth_required"; readonly requirement: AuthRequirement }
  | {
      readonly kind: "denied" | "transport" | "resource_exhausted";
      readonly reason: string;
    }
  | {
      readonly kind: "protocol";
      readonly code: number;
      readonly reason: string;
    };

export type ResolveResult =
  | {
      readonly kind: "resolved";
      readonly requestId: string;
      readonly connectionId: string;
      readonly items: readonly ContextItem[];
    }
  | {
      readonly kind: "failed";
      readonly requestId: string;
      readonly connectionId: string;
      readonly failure: ContextFailure;
      readonly origin: "local" | "response";
      readonly rejectedItems: ContextReceipt["items"];
    }
  | { readonly kind: "not_issued"; readonly failure: ContextFailure };

export type EnqueueResult =
  | { readonly kind: "queued" }
  | { readonly kind: "dropped"; readonly reason: "queue_full" | "closed" }
  | { readonly kind: "unsupported" };

export interface ResolveOptions {
  readonly signal?: AbortSignal;
  readonly queueTimeoutMs?: number;
}

export interface CloseOptions {
  readonly drainTimeoutMs?: number;
}

export interface ConnectionClosure {
  readonly connectionId: string;
  readonly reason: string;
}

export interface ClientOptions {
  readonly signal?: AbortSignal;
  readonly initializeTimeoutMs?: number;
  readonly maxPending?: number;
  readonly maxRecords?: number;
  readonly maxChangesPerSecond?: number;
  readonly diagnostics?: (code: string) => void;
}

export type InitializeOffer = Omit<InitializeParams, "connectionId">;

export interface ContextClient {
  readonly negotiated: NegotiatedConnection;
  readonly state: "ready" | "closing" | "closed";
  onClosed(listener: (closure: ConnectionClosure) => void): () => void;
  onChanged(listener: (change: ContextChange) => void): () => void;
  resolve(
    input: ResolveInput,
    options?: ResolveOptions,
  ): Promise<ResolveResult>;
  bindSession(sessionId: string, scope: Scope): void;
  notifyEvent(event: HostEvent): EnqueueResult;
  notifyReceipt(receipt: ContextReceipt): EnqueueResult;
  close(options?: CloseOptions): Promise<void>;
}

export class ConfigurationError extends Error {
  readonly code: string;

  constructor(code: string) {
    super(code);
    this.name = "ConfigurationError";
    this.code = code;
  }
}

export class ConnectionError extends Error {
  readonly code: string;
  readonly auth: AuthRequirement | undefined;

  constructor(code: string, auth?: AuthRequirement) {
    super(code);
    this.name = "ConnectionError";
    this.code = code;
    this.auth = auth;
  }
}

export function configuration<T>(operation: () => T): T {
  try {
    return operation();
  } catch {
    throw new ConfigurationError("invalid_configuration");
  }
}

export function duration(value: number): number {
  if (!Number.isSafeInteger(value) || value < 1 || value > 2147483647) {
    throw new ConfigurationError("invalid_duration");
  }

  return value;
}

export function capacity(value: number): number {
  return duration(value);
}

export function validateRequirements(
  manifest: Manifest,
  boundaries: readonly string[],
  profiles: readonly string[],
): boolean {
  return (
    manifest.requires.boundaries.every((b) => boundaries.includes(b)) &&
    manifest.requires.profiles.every((p) => profiles.includes(p))
  );
}
