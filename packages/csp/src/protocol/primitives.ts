import { z } from "zod";

export const scalarStringSchema = z
  .string()
  .refine((value) => value.isWellFormed(), "Unicode scalar string required");

export const idSchema = scalarStringSchema
  .min(1)
  .refine(
    (value) => new TextEncoder().encode(value).byteLength <= 128,
    "ID exceeds 128 bytes",
  );

export const nonemptyStringSchema = scalarStringSchema.min(1);

export const counterSchema = z
  .number()
  .int()
  .min(0)
  .max(Number.MAX_SAFE_INTEGER);

export const positiveCounterSchema = counterSchema.min(1);

export const scopeSchema = z.strictObject({
  kind: z.enum(["session", "project"]),
  id: idSchema,
});

export const sourceRefSchema = z.strictObject({
  label: scalarStringSchema,
  uri: scalarStringSchema,
});

export const tokenizerSchema = z.strictObject({
  id: nonemptyStringSchema,
  revision: nonemptyStringSchema,
});

export const profileSchema = z.enum([
  "events-v1",
  "changes-v1",
  "cancellation-v1",
]);

export const boundarySchema = z.literal("model.before_request");

export const eventTypeSchema = z.enum([
  "session.started",
  "message.received",
  "tool.started",
  "tool.completed",
  "context.compacted",
  "session.ended",
]);

export const inputFieldSchema = z.enum([
  "current_task",
  "message_text",
  "tool_name",
  "tool_arguments",
  "tool_result",
  "tool_call_ids",
  "compaction_summary",
]);

type Json = null | boolean | number | string | Json[] | { [key: string]: Json };

function isJson(value: unknown, ancestors = new Set<object>()): value is Json {
  if (value === null || typeof value === "boolean") {
    return true;
  }

  if (typeof value === "string") {
    return value.isWellFormed();
  }

  if (typeof value === "number") {
    return Number.isFinite(value);
  }

  if (typeof value !== "object" || ancestors.has(value)) {
    return false;
  }

  if (
    !Array.isArray(value) &&
    Object.getPrototypeOf(value) !== Object.prototype &&
    Object.getPrototypeOf(value) !== null
  ) {
    return false;
  }

  ancestors.add(value);
  const valid = Object.entries(value).every(
    ([k, v]) => k.isWellFormed() && isJson(v, ancestors),
  );
  ancestors.delete(value);

  return valid;
}

export const jsonValueSchema = z.custom<Json>(
  (value) => isJson(value),
  "Invalid JSON value",
);

export const inputSchema = z.strictObject({
  current_task: scalarStringSchema.optional(),
  message_text: scalarStringSchema.optional(),
  tool_name: scalarStringSchema.optional(),
  tool_arguments: jsonValueSchema.optional(),
  tool_result: jsonValueSchema.optional(),
  tool_call_ids: z.array(idSchema).optional(),
  compaction_summary: scalarStringSchema.optional(),
});

export const truncationSchema = z.strictObject({
  field: inputFieldSchema,
  reason: z.enum(["byte_limit", "policy"]),
});

export type Scope = z.infer<typeof scopeSchema>;

export type SourceRef = z.infer<typeof sourceRefSchema>;

export type TokenizerIdentity = z.infer<typeof tokenizerSchema>;

export type JsonValue = z.infer<typeof jsonValueSchema>;

export type WireInput = z.infer<typeof inputSchema>;

export function incrementCounter(value: number): number {
  return positiveCounterSchema.parse(counterSchema.parse(value) + 1);
}
