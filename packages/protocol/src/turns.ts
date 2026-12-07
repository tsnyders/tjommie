import { z } from "zod";

// How many agent turns may run at once, which are running and which wait in line, first in line first.
const Id = z.string().min(1).max(128);
const Limit = z.number().int().min(1).max(10);
export const TurnLine = z.strictObject({ limit: Limit, running: z.array(Id), waiting: z.array(Id) });
export type TurnLine = z.infer<typeof TurnLine>;

export const turnMethods = {
  "turns.line": { params: z.object({}), result: TurnLine },
  "turns.setLimit": { params: z.strictObject({ limit: Limit }), result: TurnLine },
} as const;
