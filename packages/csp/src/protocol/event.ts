import { z } from "zod";
import {
  eventTypeSchema,
  idSchema,
  inputSchema,
  positiveCounterSchema,
  truncationSchema,
} from "./primitives.ts";

const base = {
  event_id: idSchema,
  session_id: idSchema,
  sequence: positiveCounterSchema,
  truncations: z.array(truncationSchema),
};

export const eventSchema = z.union([
  z.strictObject({
    ...base,
    type: eventTypeSchema.exclude(["tool.started", "tool.completed"]),
    data: inputSchema,
  }),
  z.strictObject({
    ...base,
    type: z.literal("tool.started"),
    tool_call_id: idSchema,
    data: inputSchema,
  }),
  z.strictObject({
    ...base,
    type: z.literal("tool.completed"),
    tool_call_id: idSchema,
    data: z.strictObject({
      ...inputSchema.shape,
      outcome: z.enum(["success", "failure", "cancelled"]),
    }),
  }),
]);

export const eventParamsSchema = z.strictObject({
  connection_id: idSchema,
  event: eventSchema,
});

export type WireEvent = z.infer<typeof eventSchema>;

export type WireEventParams = z.infer<typeof eventParamsSchema>;
