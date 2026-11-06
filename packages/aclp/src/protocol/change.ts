import { z } from "zod";
import { idSchema } from "./primitives.ts";

export const changeParamsSchema = z.object({
  connection_id: idSchema,
  change_id: idSchema,
  session_id: idSchema,
  invalidated: z.array(idSchema),
});

export type WireChangeParams = z.infer<typeof changeParamsSchema>;
