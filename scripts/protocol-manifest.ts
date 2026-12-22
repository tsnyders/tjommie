import { mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { z } from "zod";
import {
  ClientMessage, DiagnosticReport, ErrorCode, HostToRelay, MessageData, NativeBrowserCommand, NativeBrowserMacCommand, NativeBrowserMacStreamMessage, NativeBrowserMount,
  NativeBrowserStreamMessage, NativeBrowserUiCommand, browserEvents, browserMacEvents, browserMacMethods, browserMethods,
  PROTOCOL_VERSION, PairingCode, PushData, RelayToHost, RemoteConfirm, RemotePreface, RemoteReady, RemoteRefused, SpeechEvent, SpeechStart,
  SpeechStatus, VaultHostCommand, events, methods,
} from "../packages/protocol/src/index.ts";
import { VaultHostJob, VaultHostReply } from "../packages/protocol/src/vault-host.ts";

// The wire contract the Rust daemon is checked against: every method and event with its JSON Schema.
// Params are what clients send (before defaults apply); results and event data are what the daemon sends.
// Refinements (IANA time zones, https-only relay URLs, unique names) don't survive the export; Rust tests them by hand.
type Schema = z.core.JSONSchema.BaseSchema | "custom";

// Schemas parsed outside method calls: the WebSocket frame, message payloads, remote and relay frames, the desktop-host bridges.
const types = {
  ClientMessage, MessageData, PairingCode, RemotePreface, RemoteConfirm, RemoteReady, RemoteRefused, RelayToHost, HostToRelay, PushData,
  NativeBrowserCommand, NativeBrowserUiCommand, NativeBrowserMount, NativeBrowserStreamMessage, VaultHostCommand, VaultHostJob, VaultHostReply, DiagnosticReport,
  SpeechStatus, SpeechEvent, SpeechStart,
};

// Zod trims a string before it checks its length: with .trim(), and inside its URL check. JSON Schema can't say that, so
// trimmed strings carry "x-trim" and Rust trims them before it validates.
function markTrim(ctx: { zodSchema: z.core.$ZodTypes; jsonSchema: z.core.JSONSchema.BaseSchema }): void {
  const def = ctx.zodSchema._zod.def;
  if (def.type !== "string") return;
  const isUrl = (value: object): boolean => "format" in value && value.format === "url";
  const trims = isUrl(def) || (def.checks ?? []).some((check) => {
    const checkDef = (check as z.core.$ZodCheckOverwrite<string>)._zod.def;
    return isUrl(checkDef) || (checkDef.check === "overwrite" && checkDef.tx(" x ") === "x");
  });
  if (trims) ctx.jsonSchema["x-trim"] = true;
}

function schema(type: z.ZodType, io: "input" | "output"): Schema {
  try {
    return z.toJSONSchema(type, { io, unrepresentable: "throw", override: markTrim });
  } catch {
    return "custom"; // Zod cannot express it (for example a transform); the Rust side gets a hand-written test.
  }
}

type Method = { params: z.ZodType; result: z.ZodType };
const methodEntries = (list: Record<string, Method>) => Object.entries(list).map(([name, method]) => ({ name, params: schema(method.params, "input"), result: schema(method.result, "output") }));
const eventEntries = (list: Record<string, z.ZodType>) => Object.entries(list).map(([name, data]) => ({ name, data: schema(data, "output") }));
const typeEntries = (list: Record<string, z.ZodType>) => Object.entries(list).map(([name, type]) => ({ name, schema: schema(type, "input") }));

// What every daemon answers. The Mac's browser entries are left out: a Mac-only method is dropped, a widened one keeps
// the shape every daemon accepts.
function base<T>(list: Record<string, T>, common: Record<string, T>, mac: Record<string, unknown>): Record<string, T> {
  return Object.fromEntries(Object.entries(list).flatMap(([name, entry]) => {
    if (!(name in mac)) return [[name, entry]];
    return name in common ? [[name, common[name]]] : [];
  }));
}

export function protocolManifest() {
  return {
    protocolVersion: PROTOCOL_VERSION,
    errorCodes: ErrorCode.options,
    methods: methodEntries(base<Method>(methods, browserMethods, browserMacMethods)),
    events: eventEntries(base<z.ZodType>(events, browserEvents, browserMacEvents)),
    types: typeEntries(types),
  };
}

// A Mac daemon's additions, `manifest-macos.json`: each entry replaces the one of its name in `manifest.json`, or adds it.
export function macManifest() {
  return {
    methods: methodEntries(browserMacMethods),
    events: eventEntries(browserMacEvents),
    types: typeEntries({ NativeBrowserCommand: NativeBrowserMacCommand, NativeBrowserStreamMessage: NativeBrowserMacStreamMessage }),
  };
}

export function manifestText(): string {
  return `${JSON.stringify(protocolManifest(), null, 2)}\n`;
}

export function macManifestText(): string {
  return `${JSON.stringify(macManifest(), null, 2)}\n`;
}

if (process.argv[1] && resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  const args = process.argv.slice(2);
  const check = args[0] === "--check";
  const file = resolve(args[check ? 1 : 0] ?? fileURLToPath(new URL("../tjommie-rs/protocol/manifest.json", import.meta.url)));
  // The Mac overlay sits beside the manifest.
  for (const [path, text] of [[file, manifestText()], [join(dirname(file), "manifest-macos.json"), macManifestText()]] as const) {
    if (check) {
      let current = "";
      try { current = readFileSync(path, "utf8").replaceAll("\r\n", "\n"); } catch { /* A missing manifest is stale. */ }
      if (current !== text) {
        console.error(`${path} is stale. Run npm run protocol:manifest and commit the result.`);
        process.exitCode = 1;
      }
    } else {
      mkdirSync(dirname(path), { recursive: true });
      writeFileSync(path, text);
    }
  }
}
