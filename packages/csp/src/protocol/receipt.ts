import { z } from "zod";
import {
  counterSchema,
  idSchema,
  nonemptyStringSchema,
  positiveCounterSchema,
  tokenizerSchema,
} from "./primitives.ts";

export const itemReceiptSchema = z
  .strictObject({
    id: idSchema.optional(),
    response_index: counterSchema.optional(),
    revision: positiveCounterSchema.optional(),
    status: z.enum([
      "included",
      "omitted_budget",
      "omitted_redundancy",
      "rejected_invalid",
      "rejected_scope",
      "aborted_before_dispatch",
      "unknown",
    ]),
  })
  .refine(
    (v) => v.id !== undefined || v.response_index !== undefined,
    "Item identity required",
  );

export const accountingSchema = z.discriminatedUnion("state", [
  z.strictObject({ state: z.literal("not_prepared") }),
  z.strictObject({
    state: z.literal("prepared"),
    tokenizer: tokenizerSchema,
    renderer_revision: nonemptyStringSchema,
    provider_block_tokens: counterSchema,
    context_container_tokens: counterSchema,
    full_input_tokens: counterSchema,
  }),
]);

export const receiptParamsSchema = z
  .strictObject({
    receipt_id: idSchema,
    connection_id: idSchema,
    session_id: idSchema,
    model_request_id: idSchema,
    resolve_request_id: idSchema,
    outcome: z.enum(["dispatched", "aborted", "unknown", "no_context"]),
    items: z.array(itemReceiptSchema),
    accounting: accountingSchema,
  })
  .refine(
    (v) =>
      v.items.every(
        (i) =>
          (i.status !== "included" || v.outcome === "dispatched") &&
          (i.status !== "unknown" || v.outcome === "unknown"),
      ),
    "Receipt outcome contradicts item submission",
  );

export type WireReceiptParams = z.infer<typeof receiptParamsSchema>;

export type WireItemReceipt = z.infer<typeof itemReceiptSchema>;

export type WireAccounting = z.infer<typeof accountingSchema>;
