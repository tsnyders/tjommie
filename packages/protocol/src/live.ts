import { z } from "zod";

// Live work: every agent at work or in line — what it works on and where, how far along, its tokens and memory.
const Count = z.number().int().nonnegative();
export const LiveWork = z.strictObject({
  botId: z.string().min(1).max(128),
  working: z.boolean(),
  place: Count.nullable(),
  startedAt: z.string().nullable(),
  doing: z.string().max(500),
  project: z.string().max(500).nullable(),
  repository: z.string().max(500).nullable(),
  stepsDone: Count,
  stepsTotal: Count,
  step: z.string().max(2000).nullable(),
  tools: Count,
  turnTokens: Count,
  contextUsed: Count.nullable(),
  contextWindow: Count.nullable(),
});
export type LiveWork = z.infer<typeof LiveWork>;

export const liveMethods = {
  "live.list": { params: z.object({}), result: z.array(LiveWork) },
} as const;
