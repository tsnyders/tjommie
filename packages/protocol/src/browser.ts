import { z } from "zod";

export const BROWSER_START_URL = "https://duckduckgo.com/";

export const BrowserControl = z.enum(["human", "bot"]);
export const BrowserState = z.object({
  botId: z.string(),
  generation: z.string(),
  control: BrowserControl,
  controlEpoch: z.number().int().nonnegative().optional(),
  privateEpoch: z.number().int().nonnegative().optional(),
  privateActive: z.boolean().optional(),
  canControl: z.boolean().optional(),
  revision: z.number().int().nonnegative().optional(),
  viewportRevision: z.number().int().nonnegative().optional(),
  busy: z.boolean().optional(),
  activePageId: z.string().nullable(),
  tabs: z.array(z.object({ id: z.string(), url: z.string(), title: z.string() })),
  dialog: z.object({ pageId: z.string(), type: z.string(), message: z.string(), defaultValue: z.string() }).nullable(),
});
export type BrowserState = z.infer<typeof BrowserState>;

const Coordinate = z.number().finite().min(0).max(4096);
const Button = z.enum(["left", "middle", "right"]);
export const BrowserInput = z.discriminatedUnion("kind", [
  z.object({ kind: z.literal("mouse"), action: z.enum(["move", "down", "up"]), x: Coordinate, y: Coordinate, button: Button.optional() }),
  z.object({ kind: z.literal("wheel"), x: Coordinate, y: Coordinate, deltaX: z.number().finite().min(-10000).max(10000), deltaY: z.number().finite().min(-10000).max(10000) }),
  z.object({ kind: z.literal("key"), action: z.enum(["down", "up"]), key: z.string().min(1).max(80) }),
  z.object({ kind: z.literal("text"), text: z.string().max(100_000) }),
]);
export type BrowserInput = z.infer<typeof BrowserInput>;
export const BrowserFrame = z.object({
  data: z.string().max(Math.ceil(2 * 1024 * 1024 / 3) * 4).regex(/^[A-Za-z0-9+/]*={0,2}$/), mime: z.literal("image/jpeg"), width: z.number().int().positive().max(4096), height: z.number().int().positive().max(4096), sequence: z.number().int().nonnegative(),
  // Encoded pixels can be downsampled. Input always uses the separately reported CSS viewport.
  viewportWidth: z.number().int().positive().optional(), viewportHeight: z.number().int().positive().optional(),
  pageId: z.string().optional(), viewportRevision: z.number().int().nonnegative().optional(), streamId: z.string().optional(),
  controlEpoch: z.number().int().nonnegative().optional(), privateEpoch: z.number().int().nonnegative().optional(),
});
export type BrowserFrame = z.infer<typeof BrowserFrame>;
// A frame of the live stream. `streamId` is required because it names what a client acknowledges.
export const StreamedBrowserFrame = BrowserFrame.extend({ streamId: z.string().min(1) });
export type StreamedBrowserFrame = z.infer<typeof StreamedBrowserFrame>;
// `browser.streamFrame`: sent only to a connection that turned the stream on. `frame: null` means the stream ended (a private
// interaction began, the browser closed or the desktop stopped it); the client goes back to polling `browser.frame`.
export const BrowserStreamFrame = z.object({ botId: z.string().min(1), frame: StreamedBrowserFrame.nullable() });
export type BrowserStreamFrame = z.infer<typeof BrowserStreamFrame>;

const Bot = { botId: z.string().min(1) };
const Session = { ...Bot, generation: z.string().min(1), controlEpoch: z.number().int().nonnegative().optional() };
const Page = { ...Session, pageId: z.string().min(1) };
export const browserMethods = {
  "browser.open": { params: z.object(Bot), result: BrowserState },
  "browser.frame": { params: z.object({ ...Bot, thumbnail: z.boolean().optional(), after: z.object({ streamId: z.string(), sequence: z.number().int().nonnegative() }).optional() }), result: z.object({ state: BrowserState, frame: BrowserFrame.nullable(), unchanged: z.boolean().optional() }) },
  "browser.control": { params: z.object({ ...Bot, control: BrowserControl, generation: z.string().min(1).optional(), controlEpoch: z.number().int().nonnegative().optional(), releaseOnly: z.boolean().optional() }), result: BrowserState },
  "browser.navigate": { params: z.object({ ...Page, url: z.string().max(8192) }), result: BrowserState },
  "browser.history": { params: z.object({ ...Page, action: z.enum(["back", "forward", "reload"]) }), result: BrowserState },
  "browser.tab": { params: z.object({ ...Session, action: z.enum(["new", "select", "close"]), pageId: z.string().optional() }), result: BrowserState },
  "browser.resize": { params: z.object({ ...Page, width: z.number().int().min(240).max(2560), height: z.number().int().min(180).max(1600) }), result: BrowserState },
  "browser.input": { params: z.object({ ...Page, input: BrowserInput, viewportRevision: z.number().int().nonnegative().optional() }), result: z.object({}) },
  "browser.dialog": { params: z.object({ ...Page, accept: z.boolean(), promptText: z.string().max(10_000).optional() }), result: BrowserState },
  // Additive: an older daemon answers `unknown_method` and the client polls `browser.frame` instead.
  "browser.stream": { params: z.object({ ...Bot, on: z.boolean(), maxFps: z.number().int().min(1).max(60).optional() }), result: BrowserState },
  // Each drawn frame is acknowledged; at most two frames per connection are ever unacknowledged.
  "browser.streamAck": { params: z.object({ ...Bot, sequence: z.number().int().nonnegative() }), result: z.object({}) },
} as const;
export const browserEvents = { "browser.streamFrame": BrowserStreamFrame } as const;

// The phone page mirror (0.9.0): a Mac daemon also streams the page as rrweb DOM events, plus pictures of the regions
// rrweb cannot copy (canvas, video, plugins). `browserMethods` and `browserEvents` above stay what every daemon answers;
// `browserMacMethods` and `browserMacEvents` replace or add entries on a Mac daemon only (`manifest-macos.json`). A Windows
// PC or an older Mac answers the new methods with `unknown_method` and ignores `kind` (it streams pictures), so the phone
// keeps pictures.
const NodeId = z.number().int().nonnegative().max(2_147_483_647); // an rrweb mirror id
const Fraction = z.number().finite().min(0).max(1);
const ScrollOffset = z.number().finite().min(-1_000_000).max(1_000_000);
const Sequence = z.number().int().nonnegative();
export const BrowserMirrorInput = z.discriminatedUnion("kind", [
  ...BrowserInput.options,
  // A tap on a replica node or a region picture, at a fraction of its box.
  z.object({ kind: z.literal("tap"), nodeId: NodeId, fx: Fraction, fy: Fraction }),
  // A drag on a region picture.
  z.object({ kind: z.literal("pointer"), nodeId: NodeId, phase: z.enum(["down", "move", "up"]), fx: Fraction, fy: Fraction }),
  // The phone's scroll position, in CSS px, of the page (no node) or of a scrolled replica node; `frac` is the vertical
  // position as a fraction of the scroll range, for a reflowed layout. On a region picture x and y are a wheel delta.
  // `seq` orders scrolls: the newest owns the position.
  z.object({ kind: z.literal("scroll"), nodeId: NodeId.optional(), frac: Fraction.optional(), x: ScrollOffset, y: ScrollOffset, seq: Sequence }),
]);
export type BrowserMirrorInput = z.infer<typeof BrowserMirrorInput>;
export const BrowserStreamKind = z.enum(["frames", "dom"]);
export type BrowserStreamKind = z.infer<typeof BrowserStreamKind>;
// One rrweb event, untrusted page data: the phone replays it in a sandboxed iframe without scripts.
export const DomEvent = z.object({ type: z.number().int().nonnegative().max(100), timestamp: z.number().finite() }).catchall(z.unknown());
export const MAX_DOM_BATCH_EVENTS = 5000;
// `browser.domEvent`: a batch of the DOM stream, in `seq` order. `snapshot: true` starts the page over from a full snapshot
// (on join, after a reset, or a new page): the phone builds a fresh replayer. The stream ends with `browser.streamFrame`
// `{frame: null}`, as the picture stream does.
export const BrowserDomEvent = z.object({ botId: z.string().min(1), streamId: z.string().min(1), seq: Sequence, snapshot: z.boolean(), events: z.array(DomEvent).max(MAX_DOM_BATCH_EVENTS) });
export type BrowserDomEvent = z.infer<typeof BrowserDomEvent>;
export const RegionRect = z.object({ x: z.number().finite(), y: z.number().finite(), width: z.number().finite().nonnegative(), height: z.number().finite().nonnegative() });
export type RegionRect = z.infer<typeof RegionRect>;
const RegionId = z.string().min(1).max(100);
// A JPEG of one region, base64. At most 1 MB.
const RegionJpeg = z.string().max(Math.ceil(1024 * 1024 / 3) * 4).regex(/^[A-Za-z0-9+/]*={0,2}$/);
// `browser.regionFrame`: the newest picture of a region, placed over the replica node `nodeId`. `jpeg: null` removes the region.
export const BrowserRegionFrame = z.object({
  botId: z.string().min(1), streamId: z.string().min(1), regionId: RegionId, nodeId: NodeId, seq: Sequence, rect: RegionRect,
  width: z.number().int().nonnegative().max(4096), height: z.number().int().nonnegative().max(4096), jpeg: RegionJpeg.nullable(),
});
export type BrowserRegionFrame = z.infer<typeof BrowserRegionFrame>;
export const MAX_RESOURCE_BYTES = 8 * 1024 * 1024;
export const browserMacMethods = {
  "browser.input": { params: z.object({ ...Page, input: BrowserMirrorInput, viewportRevision: z.number().int().nonnegative().optional() }), result: z.object({}) },
  "browser.stream": { params: z.object({ ...Bot, on: z.boolean(), maxFps: z.number().int().min(1).max(60).optional(), kind: BrowserStreamKind.optional() }), result: BrowserState },
  // `kind` is "frames" when left out. A DOM ack covers every batch up to `sequence`; a region ack names its region.
  "browser.streamAck": { params: z.object({ ...Bot, sequence: Sequence, kind: z.enum(["frames", "dom", "region"]).optional(), regionId: RegionId.optional() }), result: z.object({}) },
  // Asks for a fresh full snapshot; it arrives as a `browser.domEvent` with `snapshot: true`.
  "browser.domSnapshot": { params: z.object(Bot), result: z.object({}) },
  // A subresource the mirrored page referenced (image, stylesheet, font), fetched by the Mac with the page's cookies.
  // Any URL the page's events never named is refused.
  "browser.resource": {
    params: z.object({ ...Bot, url: z.string().min(1).max(8192) }),
    result: z.object({ contentType: z.string().max(256), data: z.string().max(Math.ceil(MAX_RESOURCE_BYTES / 3) * 4).regex(/^[A-Za-z0-9+/]*={0,2}$/) }),
  },
} as const;
export const browserMacEvents = { "browser.domEvent": BrowserDomEvent, "browser.regionFrame": BrowserRegionFrame } as const;
