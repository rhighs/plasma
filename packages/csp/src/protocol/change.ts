import { z } from "zod";
import { idSchema, positiveCounterSchema } from "./primitives.ts";

export const changeParamsSchema = z.strictObject({
  connection_id: idSchema,
  change_id: idSchema,
  session_id: idSchema,
  invalidated: z.array(
    z.strictObject({ id: idSchema, through_revision: positiveCounterSchema }),
  ),
});

export const cancelParamsSchema = z.strictObject({
  connection_id: idSchema,
  request_id: idSchema,
  reason: z.enum([
    "timeout",
    "superseded",
    "session_ended",
    "revoked",
    "caller_cancelled",
  ]),
});

export type WireChangeParams = z.infer<typeof changeParamsSchema>;

export type WireCancelParams = z.infer<typeof cancelParamsSchema>;
