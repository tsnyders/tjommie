import { z } from "zod";
import { Provider } from "./model.ts";

// Bringing agents in from a copied Tjommie data folder (plan 2026-12-09-mac-m3 §4.4-4.8). Local-only: a paired device
// is refused. Nothing secret is ever read: accounts, sign-ins, devices and sessions stay behind.

const Count = z.number().int().min(0);

// `fresh`: "Start fresh" or "Not now". `dismissed`: the offer was closed. `imported`: an import ran.
export const ImportChoice = z.enum(["fresh", "imported", "dismissed"]);
export type ImportChoice = z.infer<typeof ImportChoice>;

export const ImportSummary = z.object({
  // The source data folder's name, as the user would recognise it.
  source: z.string(),
  // When the import finished, an ISO time.
  at: z.string(),
  imported: Count,
  // Agents already on this computer (same id), left as they were.
  skipped: Count,
  routinesPaused: Count,
  // Imported agents that had a project folder, which was cleared: the user picks one on this computer.
  needsFolder: z.array(z.string()),
  // Providers the imported agents use: each needs a sign-in on this computer.
  needsSignIn: z.array(Provider),
});
export type ImportSummary = z.infer<typeof ImportSummary>;

export const ImportState = z.object({ choice: ImportChoice.nullable(), last: ImportSummary.nullable() });
export type ImportState = z.infer<typeof ImportState>;

export const ImportAgentStatus = z.discriminatedUnion("kind", [
  z.object({ kind: z.literal("new") }),
  z.object({ kind: z.literal("already_here") }),
  z.object({ kind: z.literal("renamed"), to: z.string() }),
]);

export const ImportAgent = z.object({
  id: z.string(),
  name: z.string(),
  provider: Provider,
  model: z.string(),
  messages: Count,
  // The agent's home folder files.
  bytes: Count,
  // The shared files its chats and rooms hold, copied when History and Files are both on. The space a run needs is the
  // sum over the picked agents not already here of bytes, plus fileBytes with History on, when Files is on.
  fileBytes: Count,
  status: ImportAgentStatus,
});

export const ImportPreview = z.object({
  source: z.string(),
  agents: z.array(ImportAgent),
  routines: Count,
  // Home folders and attachments: what the Files switch copies.
  totalBytes: Count,
  // Null when this computer can't tell: the import isn't held back for it.
  freeBytes: Count.nullable(),
});
export type ImportPreview = z.infer<typeof ImportPreview>;

// A data root: the folder that holds `data/tjommie.db`.
const Folder = z.string().min(1).max(4096);

export const ImportRun = z.object({
  folder: Folder,
  agents: z.array(z.string().min(1).max(64)).max(1000),
  history: z.boolean(),
  routines: z.boolean(),
  files: z.boolean(),
});

export const migrationMethods = {
  "import.state": { params: z.object({}), result: ImportState },
  "import.choose": { params: z.object({ choice: ImportChoice }), result: z.object({}) },
  "import.preview": { params: z.object({ folder: Folder }), result: ImportPreview },
  "import.run": { params: ImportRun, result: ImportSummary },
  "import.cancel": { params: z.object({}), result: z.object({}) },
} as const;

export const migrationEvents = {
  // Sent only to the connection that called import.run.
  "import.progress": z.object({ doneBytes: Count, totalBytes: Count }),
} as const;
