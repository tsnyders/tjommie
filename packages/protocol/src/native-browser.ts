import { z } from "zod";
import { BrowserInput, BrowserMirrorInput, DomEvent, MAX_DOM_BATCH_EVENTS, RegionRect, StreamedBrowserFrame } from "./browser.ts";

const Page = { generation: z.string().min(1).max(100), pageId: z.string().min(1).max(100) };
export const NativeBrowserBounds = z.object({
  x: z.number().finite().min(0).max(32768), y: z.number().finite().min(0).max(32768),
  width: z.number().finite().min(0).max(32768), height: z.number().finite().min(0).max(32768),
}).strict();
export type NativeBrowserBounds = z.infer<typeof NativeBrowserBounds>;
export const NativeBrowserMount = z.object({ visible: z.boolean(), bounds: NativeBrowserBounds, occluded: z.boolean().optional() }).strict();
export type NativeBrowserMount = z.infer<typeof NativeBrowserMount>;

// Renderer IPC accepts ONLY this subset. Tool commands belong to the private desktop-host bridge.
export const NativeBrowserUiCommand = z.discriminatedUnion("kind", [
  z.object({ kind: z.literal("open") }).strict(),
  z.object({ kind: z.literal("state") }).strict(),
  z.object({ kind: z.literal("control"), control: z.enum(["human", "bot"]) }).strict(),
  z.object({ kind: z.literal("navigate"), ...Page, url: z.string().min(1).max(8192) }).strict(),
  z.object({ kind: z.literal("history"), ...Page, action: z.enum(["back", "forward", "reload"]) }).strict(),
  z.object({ kind: z.literal("tab"), generation: Page.generation, action: z.enum(["new", "select", "close"]), pageId: Page.pageId.optional() }).strict(),
  z.object({ kind: z.literal("dialog"), ...Page, accept: z.boolean(), promptText: z.string().max(10000).optional() }).strict(),
]);
export type NativeBrowserUiCommand = z.infer<typeof NativeBrowserUiCommand>;
export const NativeBrowserToolCommand = z.object({
  kind: z.literal("tool"), name: z.string().regex(/^browser_[a-z_]+$/).max(100),
  args: z.record(z.string().max(100), z.unknown()).refine((value) => {
    try { return JSON.stringify(value).length <= 1_000_000; } catch { return false; }
  }, "Browser tool arguments exceed the size limit"),
}).strict();
export type NativeBrowserToolCommand = z.infer<typeof NativeBrowserToolCommand>;
const Controlled = { controlEpoch: z.number().int().nonnegative(), ...Page };
// Only the authenticated daemon adds controllerId. This command is excluded from renderer IPC. A Mac takes the mirror's inputs too.
const remoteAction = <Input extends typeof BrowserInput | typeof BrowserMirrorInput>(input: Input) => z.discriminatedUnion("kind", [
  z.object({ kind: z.literal("state") }).strict(),
  z.object({ kind: z.literal("frame"), thumbnail: z.boolean().optional() }).strict(),
  z.object({ kind: z.literal("disconnect") }).strict(),
  z.object({ kind: z.literal("stream"), on: z.boolean(), maxFps: z.number().int().min(1).max(60).optional() }).strict(),
  z.object({ kind: z.literal("control"), control: z.enum(["human", "bot"]), generation: Page.generation.optional(), controlEpoch: Controlled.controlEpoch.optional(), releaseOnly: z.boolean().optional() }).strict(),
  z.object({ kind: z.literal("navigate"), ...Controlled, url: z.string().min(1).max(8192) }).strict(),
  z.object({ kind: z.literal("history"), ...Controlled, action: z.enum(["back", "forward", "reload"]) }).strict(),
  z.object({ kind: z.literal("tab"), generation: Page.generation, controlEpoch: Controlled.controlEpoch, action: z.enum(["new", "select", "close"]), pageId: Page.pageId.optional() }).strict(),
  z.object({ kind: z.literal("dialog"), ...Controlled, accept: z.boolean(), promptText: z.string().max(10000).optional() }).strict(),
  z.object({ kind: z.literal("resize"), ...Controlled, width: z.number().int().min(240).max(2560), height: z.number().int().min(180).max(1600) }).strict(),
  z.object({ kind: z.literal("input"), ...Controlled, viewportRevision: z.number().int().nonnegative(), input }).strict(),
]);
export const NativeBrowserRemoteAction = remoteAction(BrowserInput);
export type NativeBrowserRemoteAction = z.infer<typeof NativeBrowserRemoteAction>;
export const NativeBrowserRemoteCommand = z.object({ kind: z.literal("remote"), controllerId: z.string().min(1).max(256), action: NativeBrowserRemoteAction }).strict();
export type NativeBrowserRemoteCommand = z.infer<typeof NativeBrowserRemoteCommand>;
// What the desktop host posts to /browser-host on its own, outside any job: live frames, and the end of a stream.
export const NativeBrowserStreamMessage = z.discriminatedUnion("kind", [
  z.object({ kind: z.literal("stream_frame"), botId: z.string().min(1).max(256), frame: StreamedBrowserFrame }).strict(),
  z.object({ kind: z.literal("stream_end"), botId: z.string().min(1).max(256), reason: z.enum(["private", "closed", "failed"]) }).strict(),
]);
export type NativeBrowserStreamMessage = z.infer<typeof NativeBrowserStreamMessage>;
export const NativeBrowserCommand = z.union([NativeBrowserUiCommand, NativeBrowserToolCommand,
  NativeBrowserRemoteCommand,
  z.object({ kind: z.literal("close") }).strict(), z.object({ kind: z.literal("delete_profile") }).strict(),
  z.object({ kind: z.literal("cancel_tools") }).strict()]);
export type NativeBrowserCommand = z.infer<typeof NativeBrowserCommand>;

// The phone page mirror, on a Mac only (`manifest-macos.json` replaces the two types above with these).
const BotId = z.string().min(1).max(256);
// What the daemon asks of the Mac's mirror: the DOM stream on or off, a fresh snapshot, or a subresource the page named.
export const NativeBrowserMirrorAction = z.discriminatedUnion("kind", [
  z.object({ kind: z.literal("dom"), on: z.boolean() }).strict(),
  z.object({ kind: z.literal("snapshot") }).strict(),
  z.object({ kind: z.literal("resource"), url: z.string().min(1).max(8192) }).strict(),
]);
export type NativeBrowserMirrorAction = z.infer<typeof NativeBrowserMirrorAction>;
export const NativeBrowserMirrorCommand = z.object({ kind: z.literal("mirror"), action: NativeBrowserMirrorAction }).strict();
export type NativeBrowserMirrorCommand = z.infer<typeof NativeBrowserMirrorCommand>;
// A resource job's reply, base64: the daemon passes it on as `browser.resource`'s result.
export const NativeBrowserResource = z.object({ contentType: z.string().max(256), data: z.string().regex(/^[A-Za-z0-9+/]*={0,2}$/) }).strict();
export type NativeBrowserResource = z.infer<typeof NativeBrowserResource>;
const NativeBrowserMacRemoteCommand = NativeBrowserRemoteCommand.extend({ action: remoteAction(BrowserMirrorInput) }).strict();
export const NativeBrowserMacCommand = z.union([NativeBrowserUiCommand, NativeBrowserToolCommand,
  NativeBrowserMacRemoteCommand, NativeBrowserMirrorCommand,
  z.object({ kind: z.literal("close") }).strict(), z.object({ kind: z.literal("delete_profile") }).strict(),
  z.object({ kind: z.literal("cancel_tools") }).strict()]);
export type NativeBrowserMacCommand = z.infer<typeof NativeBrowserMacCommand>;
// The mirror's posts: a batch of rrweb events (`snapshot: true` when it starts with a full snapshot), and region pictures
// (`jpeg: null` removes a region; `seq` counts per region). Page content is untrusted: the daemon only relays it.
export const NativeBrowserMacStreamMessage = z.discriminatedUnion("kind", [
  ...NativeBrowserStreamMessage.options,
  z.object({ kind: z.literal("dom_batch"), botId: BotId, snapshot: z.boolean(), events: z.array(DomEvent).max(MAX_DOM_BATCH_EVENTS) }).strict(),
  z.object({
    kind: z.literal("region_frame"), botId: BotId, regionId: z.string().min(1).max(100), nodeId: z.number().int().nonnegative().max(2_147_483_647),
    seq: z.number().int().nonnegative(), rect: RegionRect, width: z.number().int().nonnegative().max(4096), height: z.number().int().nonnegative().max(4096),
    jpeg: z.string().max(Math.ceil(1024 * 1024 / 3) * 4).regex(/^[A-Za-z0-9+/]*={0,2}$/).nullable(),
  }).strict(),
]);
export type NativeBrowserMacStreamMessage = z.infer<typeof NativeBrowserMacStreamMessage>;
