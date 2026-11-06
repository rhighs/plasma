import { z } from "zod";
import {
  counterSchema,
  idSchema,
  nonemptyStringSchema,
  tokenizerSchema,
} from "./primitives.ts";

const reasons = {
  omitted: ["budget", "redundancy", "aborted"],
  rejected: ["invalid", "scope"],
} as const;

export const itemReceiptSchema = z
  .object({
    id: idSchema.optional(),
    response_index: counterSchema.optional(),
    status: z.enum(["included", "omitted", "rejected", "unknown"]),
    reason: z.enum([...reasons.omitted, ...reasons.rejected]).optional(),
  })
  .refine(
    (v) => v.id !== undefined || v.response_index !== undefined,
    "Item identity required",
  )
  .refine(
    (v) =>
      v.status === "omitted" || v.status === "rejected"
        ? reasons[v.status].some((r) => r === v.reason)
        : v.reason === undefined,
    "Receipt reason contradicts status",
  );

export const accountingSchema = z.object({
  tokenizer: tokenizerSchema,
  renderer_revision: nonemptyStringSchema,
  provider_block_tokens: counterSchema,
  context_container_tokens: counterSchema,
  full_input_tokens: counterSchema,
});

export const receiptParamsSchema = z
  .object({
    receipt_id: idSchema,
    connection_id: idSchema,
    session_id: idSchema,
    model_request_id: idSchema,
    resolve_request_id: idSchema,
    outcome: z.enum(["dispatched", "aborted", "unknown", "no_context"]),
    items: z.array(itemReceiptSchema),
    accounting: accountingSchema.optional(),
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
