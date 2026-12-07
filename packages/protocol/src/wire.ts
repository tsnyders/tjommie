import { z } from "zod";
import { browserEvents, browserMethods } from "./browser.ts";
import { googleEvents, googleMethods } from "./google.ts";
import { accountEvents, accountMethods } from "./accounts.ts";
import { remoteEvents, remoteMethods } from "./remote.ts";
import { AttachmentIds, attachmentMethods } from "./attachments.ts";
import { coworkMethods } from "./cowork.ts";
import { githubMethods } from "./github.ts";
import { projectChatMethods } from "./projectChat.ts";
import { TurnLine, turnMethods } from "./turns.ts";
import { botDetailMethods } from "./botDetails.ts";
import { linearMethods } from "./linear.ts";
import { LiveWork, liveMethods } from "./live.ts";
import { projectSetupMethods } from "./projectSetup.ts";
import { projectEvents, projectMethods } from "./projects.ts";
import { diagnosticMethods } from "./diagnostics.ts";
import { vaultMethods } from "./vault.ts";
import {
  Approval,
  ApprovalDecision,
  Bot,
  BotInput,
  BotPatch,
  Exchange,
  Message,
  ModelInfo,
  Provider,
  ProviderSetup,
  Room,
  RoomInput,
  RoomPatch,
  Routine,
  RoutineInput,
  RoutinePatch,
  RoutineRun,
  Settings,
  TEAM_ROOM_ID,
} from "./model.ts";

export const PROTOCOL_VERSION = 2;

export const ErrorCode = z.enum([
  "bad_params", "not_found", "busy", "name_taken", "already_answered", "bad_state",
  "not_installed", "no_account", "unknown_method", "internal",
  "forbidden", "unavailable", "expired", "corrupt",
]);
export type ErrorCode = z.infer<typeof ErrorCode>;

const Empty = z.object({});
const Id = z.object({ id: z.string() });
const Page = { before: z.string().optional(), limit: z.number().int().min(1).max(200).default(50) };
const MessagePage = z.object({ messages: z.array(Message), hasMore: z.boolean() });
const PendingRoutineNotification = z.object({
  kind: z.literal("routine_failed"), botId: z.string(), routineId: z.string(), runId: z.string(), title: z.string(), body: z.string(),
});

// Every request the daemon answers: params are validated on arrival, results are what handlers return.
export const methods = {
  ...vaultMethods,
  ...diagnosticMethods,
  ...attachmentMethods,
  ...projectMethods,
  ...coworkMethods,
  ...githubMethods,
  ...projectSetupMethods,
  ...projectChatMethods,
  ...turnMethods,
  ...botDetailMethods,
  ...linearMethods,
  ...liveMethods,
  ...remoteMethods,
  ...accountMethods,
  ...browserMethods,
  ...googleMethods,
  "setup.status": { params: Empty, result: z.array(ProviderSetup) },
  "setup.signIn": { params: z.object({ provider: Provider }), result: z.object({ url: z.string().nullable(), attempt: z.string() }) },
  "setup.prepareCodexSandbox": { params: Empty, result: ProviderSetup.options[1] },
  "models.list": { params: z.object({ provider: Provider }), result: z.array(ModelInfo) },
  "bots.list": { params: Empty, result: z.array(Bot) },
  "bots.create": { params: BotInput, result: Bot },
  "bots.update": { params: z.object({ id: z.string(), patch: BotPatch }), result: Bot },
  "bots.delete": { params: Id, result: Empty },
  "bots.pause": { params: z.object({ id: z.string(), paused: z.boolean() }), result: Bot },
  "bots.showBrowser": { params: Id, result: Empty },
  "bots.notes": { params: Id, result: z.object({ text: z.string() }) },
  "chat.history": { params: z.object({ botId: z.string(), ...Page }), result: MessagePage },
  "chat.send": {
    params: z.object({ botId: z.string(), text: z.string().trim().min(1).max(100_000), files: z.array(z.string()).max(20).default([]), attachmentIds: AttachmentIds.optional() }),
    result: Message,
  },
  "chat.stop": { params: z.object({ botId: z.string() }), result: Empty },
  "chat.retry": { params: z.object({ messageId: z.string(), botId: z.string().optional() }), result: Message },
  "approvals.respond": { params: z.object({ approvalId: z.string(), decision: ApprovalDecision }), result: Approval },
  "room.history": { params: z.object({ ...Page, roomId: z.string().default(TEAM_ROOM_ID) }), result: MessagePage },
  "room.post": { params: z.object({ roomId: z.string().default(TEAM_ROOM_ID), text: z.string().trim().min(1).max(100_000), attachmentIds: AttachmentIds.optional() }), result: Message },
  "rooms.list": { params: Empty, result: z.array(Room) },
  "rooms.create": { params: RoomInput, result: Room },
  "rooms.update": { params: z.object({ id: z.string(), patch: RoomPatch }), result: Room },
  "rooms.delete": { params: Id, result: Empty },
  "exchanges.get": { params: Id, result: MessagePage.extend({ exchange: Exchange }) },
  "routines.list": { params: z.object({ botId: z.string().optional() }), result: z.array(Routine) },
  "routines.create": { params: RoutineInput, result: Routine },
  "routines.update": { params: z.object({ id: z.string(), patch: RoutinePatch }), result: Routine },
  "routines.delete": { params: Id, result: Empty },
  "routines.runs": { params: z.object({ routineId: z.string() }), result: z.array(RoutineRun) },
  "notifications.pending": { params: Empty, result: z.array(PendingRoutineNotification) },
  "notifications.ack": { params: z.object({ runId: z.string().min(1) }), result: Empty },
  "settings.get": { params: Empty, result: Settings },
  "settings.set": { params: Settings.partial(), result: Settings },
} as const;

const Notification = z.object({ botId: z.string(), title: z.string(), body: z.string() });

// Everything the daemon pushes to connected clients.
export const events = {
  ...projectEvents,
  ...remoteEvents,
  ...accountEvents,
  ...googleEvents,
  ...browserEvents,
  "message.added": Message,
  "message.updated": Message,
  "message.delta": z.object({ id: z.string(), conversationId: z.string(), delta: z.string() }),
  "bot.updated": Bot,
  "bot.deleted": Id,
  "approval.added": Approval,
  "approval.resolved": Approval,
  "setup.changed": z.array(ProviderSetup),
  // A provider's sign-in ended, sent after the fresh setup.changed. Also when it changed nothing: the window was
  // closed, the time ran out or the login failed.
  "setup.signInEnded": z.object({ provider: Provider, attempt: z.string() }),
  notify: z.discriminatedUnion("kind", [
    Notification.extend({ kind: z.literal("approval"), approvalId: z.string().optional() }),
    Notification.extend({ kind: z.literal("limit") }),
    Notification.extend({ kind: z.literal("routine_failed"), routineId: z.string().optional(), runId: z.string().optional() }),
    Notification.extend({ kind: z.literal("done"), roomId: z.string().max(64).optional() }),
    Notification.extend({ kind: z.literal("failed"), roomId: z.string().max(64).optional() }),
  ]),
  "routine.updated": Routine,
  "routine.deleted": Id,
  "room.updated": Room,
  "room.deleted": Id,
  "routine.run": RoutineRun,
  "settings.changed": Settings,
  "turns.changed": TurnLine,
  "live.changed": z.array(LiveWork),
} as const;

export type MethodName = keyof typeof methods;
export type ParamsIn<M extends MethodName> = z.input<(typeof methods)[M]["params"]>;
export type ParamsOut<M extends MethodName> = z.output<(typeof methods)[M]["params"]>;
export type Result<M extends MethodName> = z.output<(typeof methods)[M]["result"]>;
export type EventName = keyof typeof events;
export type EventData<E extends EventName> = z.output<(typeof events)[E]>;

export const ClientMessage = z.discriminatedUnion("type", [
  z.object({ type: z.literal("hello"), protocol: z.number().int(), token: z.string() }),
  z.object({ type: z.literal("req"), id: z.number().int(), method: z.string(), params: z.unknown() }),
]);
export type ClientMessage = z.infer<typeof ClientMessage>;

export type ServerMessage =
  | { type: "welcome"; protocol: number }
  | { type: "res"; id: number; ok: true; result: unknown }
  | { type: "res"; id: number; ok: false; error: { code: ErrorCode; message: string } }
  | { type: "event"; event: EventName; data: unknown };
