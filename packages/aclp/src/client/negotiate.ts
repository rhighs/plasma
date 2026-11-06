import { randomUUID } from "node:crypto";
import {
  initializeMapping,
  initializeResultMapping,
  manifestMapping,
  type InitializeParams,
  type Manifest,
  type NegotiatedConnection,
  type DecodedFrame,
} from "../protocol/index.ts";
import type { MessageTransport } from "../transport-stdio/index.ts";
import { authRequirementOf } from "./auth-requirement.ts";
import {
  ConfigurationError,
  ConnectionError,
  configuration,
  duration,
  validateRequirements,
  type InitializeOffer,
  type AuthRequirement,
  type ClientOptions,
} from "./client-contract.ts";

export function prepareOffer(
  manifest: Manifest,
  offer: InitializeOffer,
): InitializeParams {
  configuration(() => manifestMapping.toWire(manifest));
  const params = configuration(() =>
    initializeMapping.fromWire(
      initializeMapping.toWire({ ...offer, connectionId: randomUUID() }),
    ),
  );

  if (
    !validateRequirements(
      manifest,
      params.capabilities.boundaries,
      params.capabilities.profiles,
    )
  ) {
    throw new ConfigurationError("unsupported_requirements");
  }

  return params;
}

export interface Negotiation {
  readonly connection: NegotiatedConnection;
  readonly buffered: DecodedFrame[];
  readonly release: () => void;
}

export function negotiate(
  manifest: Manifest,
  transport: MessageTransport,
  params: InitializeParams,
  options: ClientOptions,
): Promise<Negotiation> {
  const timeout = duration(options.initializeTimeoutMs ?? 5000);
  return new Promise((resolve, reject) => {
    let done = false;
    let offFrame = (): void => {};
    let offClose = (): void => {};
    const timer = setTimeout(() => fail("initialize_timeout"), timeout);
    const abort = (): void => fail("cancelled");

    function clean(): void {
      clearTimeout(timer);
      offFrame();
      offClose();
      options.signal?.removeEventListener("abort", abort);
    }

    function fail(code: string, auth?: AuthRequirement): void {
      if (done) {
        return;
      }

      done = true;
      clean();
      void transport.close();
      reject(new ConnectionError(code, auth));
    }

    const id = randomUUID();
    const buffered: DecodedFrame[] = [];
    let initialized = false;

    function frame(frame: DecodedFrame): void {
      if (initialized) {
        if (buffered.length >= 32) {
          void transport.close("protocol_error");
          return;
        }

        buffered.push(frame);

        return;
      }

      const message = frame.message;

      if (
        "id" in message &&
        message.id === id &&
        "error" in message &&
        message.error.code === -32007
      ) {
        const auth = authRequirementOf(message.error.data);
        if (auth) {
          fail("auth_required", auth);
          return;
        }
      }

      if (!("id" in message) || message.id !== id || !("result" in message)) {
        fail("invalid_initialize");
        return;
      }

      try {
        const result = initializeResultMapping.fromWire(message.result);

        if (
          !params.versions.includes(result.version) ||
          result.server.id !== manifest.server.id ||
          !validateRequirements(
            manifest,
            params.capabilities.boundaries,
            result.profiles,
          ) ||
          !result.profiles.every((x) =>
            params.capabilities.profiles.includes(x),
          )
        ) {
          fail("invalid_negotiation");
          return;
        }

        const connection: NegotiatedConnection = {
          connectionId: params.connectionId,
          installationId: params.installationId,
          version: result.version,
          server: result.server,
          profiles: result.profiles,
          boundaries: params.capabilities.boundaries,
          grants: params.grants,
          limits: {
            maxFrameBytes: Math.min(
              params.limits.maxFrameBytes,
              result.limits.maxFrameBytes,
            ),
            maxInflightResolves: Math.min(
              params.limits.maxInflightResolves,
              result.limits.maxInflightResolves,
            ),
          },
          residency: params.capabilities.residency,
        };
        transport.setLimits(connection.limits);
        done = true;
        initialized = true;
        clearTimeout(timer);
        offClose();
        options.signal?.removeEventListener("abort", abort);
        resolve({ connection, buffered, release: offFrame });
      } catch {
        fail("invalid_negotiation");
      }
    }

    offClose = transport.onClosed(() => fail("transport_closed"));

    if (done) {
      offClose();
      return;
    }

    offFrame = transport.onFrame(frame);
    options.signal?.addEventListener("abort", abort, { once: true });

    if (options.signal?.aborted) {
      fail("cancelled");
      return;
    }

    try {
      if (
        transport.send({
          jsonrpc: "2.0",
          id,
          method: "initialize",
          params: initializeMapping.toWire(params),
        }).kind !== "queued"
      ) {
        fail("transport_closed");
      }
    } catch {
      fail("invalid_initialize");
    }
  });
}
