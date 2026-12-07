import { z } from "zod";

// Each agent's thinking level (absent: the CLI's default) and the Paseo profile it came from, apart from the strict Bot.
const Id = z.string().min(1).max(128);
export const Effort = z.enum(["low", "medium", "high", "xhigh", "max"]);
export type Effort = z.infer<typeof Effort>;
export const BotDetails = z.strictObject({ botId: Id, effort: Effort.nullable(), paseoId: z.string().max(200).nullable() });
export type BotDetails = z.infer<typeof BotDetails>;

export const botDetailMethods = {
  "bots.details": { params: z.object({}), result: z.array(BotDetails) },
  "bots.setDetails": { params: BotDetails, result: z.object({}) },
} as const;
