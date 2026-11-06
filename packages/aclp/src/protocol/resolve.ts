import { z } from "zod";
import {
  boundarySchema,
  counterSchema,
  idSchema,
  inputSchema,
  positiveCounterSchema,
  scalarStringSchema,
  scopeSchema,
  sourceRefSchema,
  tokenizerSchema,
  truncationSchema,
} from "./primitives.ts";

export const budgetSchema = z.object({
  max_tokens: counterSchema,
  max_items: counterSchema,
  max_bytes: counterSchema,
  tokenizer: tokenizerSchema,
});

export const itemSchema = z.object({
  id: idSchema,
  content: scalarStringSchema,
  scope: scopeSchema,
  relevance: z.number().min(0).max(1).optional(),
  source_refs: z.array(sourceRefSchema).optional(),
});

export const resolveParamsSchema = z.object({
  connection_id: idSchema,
  session_id: idSchema,
  model_request_id: idSchema,
  boundary: boundarySchema,
  generation: counterSchema,
  scope: scopeSchema,
  cause_event_ids: z.array(idSchema),
  input: inputSchema,
  truncations: z.array(truncationSchema),
  budget: budgetSchema,
  timeout_ms: positiveCounterSchema,
});

export const resolveResultSchema = z.object({
  items: z.array(itemSchema),
});

export type WireItem = z.infer<typeof itemSchema>;

export type WireBudget = z.infer<typeof budgetSchema>;

export type WireResolveParams = z.infer<typeof resolveParamsSchema>;

export type WireResolveResult = z.infer<typeof resolveResultSchema>;
