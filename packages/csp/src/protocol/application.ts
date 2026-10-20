import type { z } from "zod";
import { inputSchema } from "./primitives.ts";
import {
  itemSchema,
  budgetSchema,
  resolveParamsSchema,
  resolveResultSchema,
} from "./resolve.ts";
import {
  initializeParamsSchema,
  initializeResultSchema,
  grantsSchema,
  limitsSchema,
} from "./initialize.ts";
import { eventParamsSchema } from "./event.ts";
import { changeParamsSchema, cancelParamsSchema } from "./change.ts";
import { receiptParamsSchema } from "./receipt.ts";
import { manifestSchema } from "./manifest.ts";

// Only protocol-owned keys are renamed. Arbitrary tool JSON and enum values stay opaque.
const names: Readonly<Record<string, string>> = {
  manifest_version: "manifestVersion",
  input_fields: "inputFields",
  installation_id: "installationId",
  connection_id: "connectionId",
  max_frame_bytes: "maxFrameBytes",
  max_inflight_resolves: "maxInflightResolves",
  session_id: "sessionId",
  model_request_id: "modelRequestId",
  cause_event_ids: "causeEventIds",
  timeout_ms: "timeoutMs",
  max_tokens: "maxTokens",
  max_items: "maxItems",
  max_bytes: "maxBytes",
  source_refs: "sourceRefs",
  current_task: "currentTask",
  message_text: "messageText",
  tool_name: "toolName",
  tool_arguments: "toolArguments",
  tool_result: "toolResult",
  tool_call_ids: "toolCallIds",
  compaction_summary: "compactionSummary",
  event_id: "eventId",
  tool_call_id: "toolCallId",
  change_id: "changeId",
  through_revision: "throughRevision",
  request_id: "requestId",
  receipt_id: "receiptId",
  resolve_request_id: "resolveRequestId",
  response_index: "responseIndex",
  renderer_revision: "rendererRevision",
  provider_block_tokens: "providerBlockTokens",
  context_container_tokens: "contextContainerTokens",
  full_input_tokens: "fullInputTokens",
};

const reverse: Readonly<Record<string, string>> = Object.fromEntries(
  Object.entries(names).map(([a, b]) => [b, a]),
);

function project(
  value: unknown,
  keys: Readonly<Record<string, string>>,
): unknown {
  if (Array.isArray(value)) {
    return value.map((v) => project(v, keys));
  }

  if (value === null || typeof value !== "object") {
    return value;
  }

  for (const key of Object.keys(value)) {
    if (keys === reverse && Object.hasOwn(names, key)) {
      throw new TypeError("wire_key_in_application");
    }
  }

  return Object.fromEntries(
    Object.entries(value).map(([key, v]) => [
      Object.hasOwn(keys, key) ? keys[key] : key,
      ["tool_arguments", "tool_result", "toolArguments", "toolResult"].includes(
        key,
      )
        ? v
        : project(v, keys),
    ]),
  );
}

type Camel<S extends string> = S extends `${infer A}_${infer B}`
  ? `${A}${Capitalize<Camel<B>>}`
  : S;

export type Application<T> = T extends readonly (infer V)[]
  ? Application<V>[]
  : T extends object
    ? {
        [K in keyof T as K extends string ? Camel<K> : K]: K extends
          | "tool_arguments"
          | "tool_result"
          ? T[K]
          : Application<T[K]>;
      }
    : T;

export interface Mapping<W> {
  fromWire(value: unknown): Application<W>;
  toWire(value: Application<W>): W;
}

function mapping<S extends z.ZodType>(schema: S): Mapping<z.output<S>> {
  function isApplication(value: unknown): value is Application<z.output<S>> {
    return schema.safeParse(project(value, reverse)).success;
  }

  return {
    fromWire(value: unknown): Application<z.output<S>> {
      const mapped = project(schema.parse(value), names);

      if (!isApplication(mapped)) {
        throw new TypeError("invalid_application_projection");
      }

      return mapped;
    },

    toWire(value: Application<z.output<S>>): z.output<S> {
      return schema.parse(project(value, reverse));
    },
  };
}

export const inputMapping = mapping(inputSchema);

export const itemMapping = mapping(itemSchema);

export const budgetMapping = mapping(budgetSchema);

export const resolveMapping = mapping(resolveParamsSchema);

export const resolveResultMapping = mapping(resolveResultSchema);

export const initializeMapping = mapping(initializeParamsSchema);

export const initializeResultMapping = mapping(initializeResultSchema);

export const grantsMapping = mapping(grantsSchema);

export const limitsMapping = mapping(limitsSchema);

export const eventMapping = mapping(eventParamsSchema);

export const changeMapping = mapping(changeParamsSchema);

export const cancelMapping = mapping(cancelParamsSchema);

export const receiptMapping = mapping(receiptParamsSchema);

export const manifestMapping = mapping(manifestSchema);

export type ContextItem = Application<z.infer<typeof itemSchema>>;

export type ResolveBudget = Application<z.infer<typeof budgetSchema>>;

export type ResolveInput = Omit<
  Application<z.infer<typeof resolveParamsSchema>>,
  "connectionId"
>;

export type InitializeParams = Application<
  z.infer<typeof initializeParamsSchema>
>;

export type InitializeResult = Application<
  z.infer<typeof initializeResultSchema>
>;

export type HostEvent = Application<z.infer<typeof eventParamsSchema>>["event"];

export type ContextChange = Application<z.infer<typeof changeParamsSchema>>;

export type ContextReceipt = Application<z.infer<typeof receiptParamsSchema>>;

export type Manifest = Application<z.infer<typeof manifestSchema>>;

export type Grants = Application<z.infer<typeof grantsSchema>>;

export type Limits = Application<z.infer<typeof limitsSchema>>;
