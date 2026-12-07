import { z } from "zod";
import { ModelInfo, Provider } from "./model.ts";
import { ProjectRole } from "./projects.ts";

// The project chat's data, kept apart from the strict wire objects so older apps never see it: how full an agent's
// memory is, agents' one-line descriptions, and the agents a project's lead drafts for the owner to review.
const Id = z.string().min(1).max(128);
const Tokens = z.number().int().nonnegative();
export const ChatContext = z.strictObject({ used: Tokens.nullable(), window: Tokens.nullable(), model: z.string() });
export type ChatContext = z.infer<typeof ChatContext>;
const Description = z.string().max(140);
export const BotDescription = z.strictObject({ botId: Id, text: Description });
export type BotDescription = z.infer<typeof BotDescription>;
export const AgentDraftFields = z.strictObject({
  name: z.string().trim().min(1).max(40),
  role: ProjectRole,
  provider: Provider,
  model: z.string().min(1).max(128),
  accountId: Id.nullable(),
  description: Description,
  instructions: z.string().max(20000),
});
export type AgentDraftFields = z.infer<typeof AgentDraftFields>;
export const AgentDraft = z.strictObject({
  id: Id,
  projectId: Id,
  leadId: Id,
  fields: AgentDraftFields,
  nameTaken: z.boolean(),
  createdAt: z.string(),
});
export type AgentDraft = z.infer<typeof AgentDraft>;

const ById = z.object({ id: z.string() });
export const projectChatMethods = {
  "chat.context": { params: ById, result: ChatContext },
  // The chosen agent's next answer first reads the recent conversation of the chat the owner came from.
  "chat.handOver": { params: z.strictObject({ botId: Id, fromBotId: Id }), result: z.object({}) },
  // Paseo's agent profiles on the host computer, read-only, to import as agents.
  "paseo.profiles": {
    params: z.object({}),
    result: z.array(
      z.strictObject({ id: z.string(), name: z.string(), provider: z.string(), model: z.string(), notes: z.string(), mode: z.string(), thinking: z.string() }),
    ),
  },
  "bots.descriptions": { params: z.object({}), result: z.array(BotDescription) },
  "bots.setDescription": { params: BotDescription, result: z.object({}) },
  "models.more": { params: z.object({ provider: Provider }), result: z.array(ModelInfo) },
  "projects.drafts": { params: ById, result: z.array(AgentDraft) },
  // The owner made the agent (bots.create, then the team's update); this marks the draft saved as that agent.
  "projects.saveDraft": { params: z.strictObject({ id: Id, botId: Id }), result: z.object({}) },
  "projects.discardDraft": { params: ById, result: z.object({}) },
} as const;
