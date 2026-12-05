import { z } from "zod";

const Id = z.string().min(1).max(128);
export const CoworkId = z.string().regex(/^[a-z0-9]{8,32}$/);
export const CoworkWork = z.strictObject({ task: z.string().max(80), branch: z.string().max(200), base: z.string().max(200), files: z.array(z.string().max(400)).max(50) });
export type CoworkWork = z.infer<typeof CoworkWork>;
export const CoworkNote = z.strictObject({ v: z.literal(1), id: CoworkId, name: z.string().min(1).max(40), updatedAt: z.string().datetime({ offset: true }),
  work: z.array(CoworkWork).max(10), branches: z.array(z.string().max(200)).max(20) });
export type CoworkNote = z.infer<typeof CoworkNote>;
export const CoworkRemote = z.string().regex(/^[A-Za-z0-9][A-Za-z0-9._-]{0,63}$/);
export const CoworkSettings = z.strictObject({ enabled: z.boolean(), name: z.string().trim().min(1).max(40), remote: CoworkRemote, id: CoworkId });
export type CoworkSettings = z.infer<typeof CoworkSettings>;
export const CoworkFriendState = z.enum(["pending", "friend", "ignored"]);
export const CoworkFriend = z.strictObject({ id: CoworkId, name: z.string(), state: CoworkFriendState, updatedAt: z.string().nullable(), idle: z.boolean(),
  work: z.array(CoworkWork), branches: z.array(z.strictObject({ name: z.string(), files: z.array(z.string()) })), overlap: z.array(z.string()) });
export type CoworkFriend = z.infer<typeof CoworkFriend>;
export const CoworkBranch = z.strictObject({ name: z.string(), files: z.array(z.string()) });
export const CoworkMe = z.strictObject({ name: z.string(), work: z.array(CoworkWork), branches: z.array(CoworkBranch) });
export type CoworkMe = z.infer<typeof CoworkMe>;
export const CoworkView = z.strictObject({ projectId: Id, settings: CoworkSettings.nullable(), me: CoworkMe.nullable(), friends: z.array(CoworkFriend), lastSyncAt: z.string().nullable(), problem: z.string().nullable() });
export type CoworkView = z.infer<typeof CoworkView>;

const ProjectRef = { projectId: Id };
export const coworkMethods = {
  "cowork.get": { params: z.strictObject(ProjectRef), result: CoworkView },
  "cowork.configure": { params: z.strictObject({ ...ProjectRef, enabled: z.boolean(), name: z.string().max(200), remote: z.string().max(200) }), result: CoworkView },
  "cowork.setFriend": { params: z.strictObject({ ...ProjectRef, friendId: CoworkId, state: z.enum(["friend", "ignored", "removed"]) }), result: CoworkView },
  "cowork.sync": { params: z.strictObject(ProjectRef), result: CoworkView },
} as const;
