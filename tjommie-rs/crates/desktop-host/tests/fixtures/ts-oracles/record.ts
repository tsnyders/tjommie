// Records what the retired TypeScript desktop's device keys and login vault did, as fixed files for the cross-implementation
// tests (tests/cred_probe.rs and tests/vault_storage.rs), so those tests no longer need node or the TypeScript code. Run
// once, before packages/desktop was removed, from the repository root:
//   node --disable-warning=ExperimentalWarning tjommie-rs/crates/desktop-host/tests/fixtures/ts-oracles/record.ts
// Everything is synthetic and fixed: data roots, keys, UUIDs and a made-up password. No real credential store is touched:
// the Credential Manager transport is replaced by a recording one, so only what the TypeScript would have sent it is kept.
import cryptoModule from "node:crypto";
import { copyFileSync, existsSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { syncBuiltinESMExports } from "node:module";
import pathModule, { join } from "node:path";
import { tmpdir } from "node:os";
import { DatabaseSync } from "node:sqlite";
import { credentialNamespace, type CredentialTransport } from "../../../../../../packages/desktop/src/credential-transport.ts";
import { createDeviceKeys } from "../../../../../../packages/desktop/src/device-keys.ts";
import { validateVaultSecret, VaultRecords, WindowsLoginCredentials } from "../../../../../../packages/desktop/src/vault-storage.ts";
import type { LoginEntry } from "../../../../../../packages/protocol/src/vault.ts";

const out = import.meta.dirname;
const SECRET = "Synthetic-Login-Secret-ABSENT-FROM-OUTPUT-7d14";
const TIME = "2026-11-15T10:00:00.000Z";

/** Runs `run` with node:path's `resolve` as on Windows, so the namespaces are the ones the desktop derived there. */
function asOnWindows<T>(run: () => T): T {
  const posix = pathModule.resolve;
  pathModule.resolve = pathModule.win32.resolve;
  syncBuiltinESMExports();
  try { return run(); } finally { pathModule.resolve = posix; syncBuiltinESMExports(); }
}

/** A Credential Manager stand-in that records every call and answers reads from `stored`. */
function recorder(stored: Map<string, string> = new Map()) {
  const calls: { operation: string; target: string; key?: string }[] = [];
  const transport: CredentialTransport = async (input) => {
    calls.push({ ...input });
    if (input.operation === "write") stored.set(input.target, input.key ?? "");
    if (input.operation === "delete") stored.delete(input.target);
    return input.operation === "read" ? stored.get(input.target) ?? null : null;
  };
  return { calls, stored, transport };
}

const hex = (bytes: Uint8Array): string => Buffer.from(bytes).toString("hex");
const pattern = (length: number, descending: boolean): Uint8Array =>
  Uint8Array.from({ length }, (_, index) => (descending ? 255 - (index % 256) : index % 256));
async function outcome<T>(run: () => Promise<T>): Promise<{ ok: T } | { error: string }> {
  try { return { ok: await run() }; } catch (error) { return { error: error instanceof Error ? error.message : String(error) }; }
}

// ---- Device keys (device-keys.ts over credential-transport.ts) ----
const deviceRoot = "C:\\synthetic-device-keys";
const deviceRoots = [deviceRoot, "C:/Synthetic-Device-Keys/", "C:\\synthetic\\..\\SYNTHETIC-device-keys", "D:\\"];
const deviceTable = recorder();
const keys = asOnWindows(() => createDeviceKeys(deviceRoot, deviceTable.transport));
const sealed = [];
for (const [name, key] of [["probe-from-typescript", pattern(1920, false)], ["probe-from-rust", pattern(32, true)], ["one.byte_key-1", Uint8Array.of(255)]] as const) {
  await keys.seal(name, key);
  const write = deviceTable.calls.at(-1)!;
  const read = await keys.read(name);
  if (read === null || hex(read) !== hex(key)) throw new Error(`The TypeScript did not read back ${name}.`);
  sealed.push({ name, keyHex: hex(key), target: write.target, stored: write.key });
}
await keys.delete("probe-from-rust");
const deletedTarget = deviceTable.calls.at(-1)!.target;
const storedReads = [];
for (const stored of ["AA", "_-8", "AAE=", "AAE", "AB", "a+b/", "A", "AAAA AAAA", "A".repeat(2560), "A".repeat(2561)]) {
  const table = recorder(new Map([[sealed[0]!.target, stored]]));
  const reader = asOnWindows(() => createDeviceKeys(deviceRoot, table.transport));
  const read = await outcome(() => reader.read("probe-from-typescript"));
  storedReads.push("ok" in read ? { stored, keyHex: read.ok === null ? null : hex(read.ok) } : { stored, error: read.error });
}
const names = [];
for (const name of ["", "Upper", "a/b", "x".repeat(64), "x".repeat(65), "ü", "dots.and_under-scores"]) {
  const table = recorder();
  const sealer = asOnWindows(() => createDeviceKeys(deviceRoot, table.transport));
  const sealedName = await outcome(() => sealer.seal(name, Uint8Array.of(1)));
  names.push("ok" in sealedName ? { name, target: table.calls[0]!.target } : { name, error: sealedName.error });
}
const keyLengths = [];
for (const length of [0, 1, 1920, 1921]) {
  const table = recorder();
  const sealer = asOnWindows(() => createDeviceKeys(deviceRoot, table.transport));
  const sealedKey = await outcome(() => sealer.seal("length", pattern(length, false)));
  keyLengths.push("ok" in sealedKey ? { length, storedLength: table.calls[0]!.key!.length } : { length, error: sealedKey.error });
}
writeFileSync(join(out, "device-keys.json"), `${JSON.stringify({
  about: "Recorded from the TypeScript desktop's device-keys.ts by record.ts (in git history), before packages/desktop was removed. Synthetic keys only.",
  root: deviceRoot,
  namespaces: deviceRoots.map((root) => ({ root, namespace: asOnWindows(() => credentialNamespace(root)) })),
  sealed,
  deletedTarget,
  storedReads,
  names,
  keyLengths,
}, null, 2)}\n`);

// ---- Login vault (vault-storage.ts) ----
let uuid = 0;
const realUuid = cryptoModule.randomUUID;
cryptoModule.randomUUID = () => `00000000-0000-4000-8000-${String(++uuid).padStart(12, "0")}`;
syncBuiltinESMExports();
const scratch = mkdtempSync(join(tmpdir(), "tjommie-ts-oracle-"));
const databasePath = join(scratch, "data", "logins.sqlite");
const entry = (id: string, botId: string, revision: number, name = "Synthetic account"): LoginEntry =>
  ({ id, name, origin: "https://login.invalid", botId, revision, createdAt: TIME, updatedAt: TIME });
const first = entry("11111111-1111-4111-8111-111111111111", "bot", 1);
const second = entry("22222222-2222-4222-8222-222222222222", "other", 1);
const renamed = entry(first.id, "bot", 2, "Synthetic account, renamed");
let snapshot;
const records = new VaultRecords(databasePath);
try {
  const firstReference = records.prepare(); records.saved(first, firstReference);
  const secondReference = records.prepare(); records.saved(second, secondReference);
  const renamedReference = records.prepare(); records.saved(renamed, renamedReference, 1);
  snapshot = {
    steps: [
      { save: first, reference: firstReference },
      { save: second, reference: secondReference },
      { save: renamed, reference: renamedReference, previousRevision: 1 },
    ],
    pending: records.pending(),
    list: records.list(),
    listBot: records.list("bot"),
  };
} finally {
  records.close();
}
cryptoModule.randomUUID = realUuid;
syncBuiltinESMExports();
if (existsSync(`${databasePath}-wal`)) throw new Error("The records were not checkpointed on close.");
const database = new DatabaseSync(databasePath);
const rows = database.prepare("SELECT id, data, reference FROM logins ORDER BY rowid").all();
const schema = database.prepare("SELECT type, name, tbl_name AS tableName, sql FROM sqlite_master ORDER BY name").all();
const journalMode = (database.prepare("PRAGMA journal_mode").get() as { journal_mode: string }).journal_mode;
database.close();
copyFileSync(databasePath, join(out, "vault.sqlite"));
rmSync(scratch, { recursive: true, force: true });

const vaultRoot = "C:\\synthetic-vault-records";
const vaultRoots = [vaultRoot, "C:/Synthetic-Vault-Records/", "C:\\synthetic\\..\\SYNTHETIC-vault-records", "D:\\"];
const vaultTable = recorder();
const credentials = asOnWindows(() => new WindowsLoginCredentials(vaultRoot, vaultTable.transport));
const reference = snapshot.steps[2]!.reference;
await credentials.write(reference, { username: "alice", password: SECRET });
const written = vaultTable.calls.at(-1)!;
const readBack = await credentials.read(reference);
if (readBack?.username !== "alice" || readBack.password !== SECRET) throw new Error("The TypeScript did not read its secret back.");

// Secrets validateVaultSecret takes or refuses, at its limits: 320 username bytes and 2500 bytes of stored JSON.
const jsonBytes = (username: string, password: string): number => Buffer.byteLength(JSON.stringify({ username, password }), "utf8");
const filling = (prefix: string, total: number): string => {
  let password = prefix;
  while (jsonBytes("u", password) < total) password += "p";
  if (jsonBytes("u", password) !== total) throw new Error("No exact fill.");
  return password;
};
const secrets = [
  ["alice", SECRET], ["", "p"], ["u", ""], ["a\nb", "p"], ["u", "p\r"], ["u", "p\u0000"], ["u", "tab\there"],
  ["u".repeat(320), "p"], ["u".repeat(321), "p"], ["é".repeat(160), "p"], ["é".repeat(161), "p"],
  ["u", filling("", 2500)], ["u", filling("", 2501)],
  ["u", filling("\"\\\t\u0001€", 2500)], ["u", filling("\"\\\t\u0001€", 2501)],
].map(([username, password]) => {
  let accepted = true;
  try { validateVaultSecret({ username: username!, password: password! }); } catch { accepted = false; }
  return { username, password, accepted };
});

// Blobs the TypeScript read takes or refuses (Credential Manager returns them as UTF-8 text).
const blobs = [];
for (const blob of [written.key!, `{"username":"alice","password":"${SECRET}","extra":1}`, `{"password":"${SECRET}","username":"alice"}`,
  `{"username":"alice"}`, `{"username":"alice","password":7}`, `{"username":"","password":"${SECRET}"}`, `{"username":"alice","password":"a\\nb"}`, "not json", "null"]) {
  const table = recorder(new Map([[written.target, blob]]));
  const reader = asOnWindows(() => new WindowsLoginCredentials(vaultRoot, table.transport));
  const read = await outcome(() => reader.read(reference));
  blobs.push("ok" in read ? { blob, username: read.ok?.username, password: read.ok?.password } : { blob, error: read.error });
}

writeFileSync(join(out, "vault.json"), `${JSON.stringify({
  about: "Recorded from the TypeScript desktop's vault-storage.ts by record.ts (in git history), before packages/desktop was removed. vault.sqlite is the records file it wrote. Synthetic logins and password only.",
  root: vaultRoot,
  namespaces: vaultRoots.map((root) => ({ root, namespace: asOnWindows(() => credentialNamespace(root)) })),
  records: { ...snapshot, rows, schema, journalMode },
  secret: { reference, username: "alice", password: SECRET, target: written.target, blob: written.key },
  secrets,
  blobs,
}, null, 2)}\n`);
console.log("Recorded device-keys.json, vault.json and vault.sqlite.");
