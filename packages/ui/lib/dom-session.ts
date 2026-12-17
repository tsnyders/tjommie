import type { Replayer } from "rrweb";

// The phone's live copy of the agent's page (B5c): the Mac's recorder (rrweb, B5a) sends the page as a full snapshot and then its
// changes, through the daemon's DOM lane (B5b), and this rebuilds it in a sandboxed iframe (rrweb's own: sandbox="allow-same-origin",
// never allow-scripts), so the phone's scroll and pinch stay local. Taps, typing and scrolls go back to the Mac's page, the only real one.
// No URL of the page is ever loaded by the phone: every image, font and stylesheet URL in the events is swapped for a placeholder before
// rrweb sees it, fetched through the daemon (`browser.resource`) and put in as a blob URL. When the copy can't work (an old daemon, a
// Windows PC, the recorder failed, a snapshot over 8 MB) the panel keeps today's picture stream.

// ---- The DOM lane's wire shapes (B5b), kept here until its protocol commit lands in @tjommie/protocol. ----
// `events`: the recorder's batch as JSON or gzip+base64 JSON; null means the lane ended (`reason` "fallback" when the page can't be copied).
export type DomEventBatch = { botId: string; streamId: string; seq: number; events: string | RecordedEvent[] | null; reason?: string };
export type DomInput =
  | { kind: "tap"; nodeId: number; fx: number; fy: number }
  | { kind: "scroll"; nodeId?: number; frac?: number; x: number; y: number; seq: number }
  | { kind: "key"; action: "down" | "up"; key: string }
  | { kind: "text"; text: string };
export type DomResource = { contentType: string; data: string }; // base64

export type Json = string | number | boolean | null | Json[] | { [key: string]: Json };
export type JsonObject = { [key: string]: Json };
export type RecordedEvent = { type: number; data: JsonObject; timestamp: number };

// rrweb's numbers (EventType, IncrementalSource), not imported so the rrweb bundle loads only when a copy is shown.
const FULL_SNAPSHOT = 2, INCREMENTAL = 3, META = 4, CUSTOM = 5;
const MUTATION = 0, SCROLL = 3, VIEWPORT = 4, INPUT = 5, CANVAS = 9, STYLE_RULE = 8, STYLE_DECLARATION = 13;

export const SNAPSHOT_LIMIT = 8 * 1024 * 1024; // raw bytes; a bigger page is shown as pictures
const SCROLL_HOLD_MS = 500; // the side that scrolled last owns scrolling this long after its last scroll
const SCROLL_ACK_WAIT_MS = 1500; // a phone scroll the Mac never acknowledged stops holding the Mac's scrolls after this
const TYPING_ECHO_MS = 800; // the field being typed in keeps the phone's text this long after the last key
const RESOURCE_CACHE = 400;
const RESOURCE_PARALLEL = 4;

// What the session needs from the panel: the daemon's calls on the connection, and who may act on the page.
export type DomPorts = {
  stream: (on: boolean) => Promise<unknown>; // browser.stream {kind: "dom"}
  snapshot: () => Promise<unknown>; // browser.domSnapshot: a fresh snapshot, sent as the next batch
  input: (input: DomInput) => Promise<unknown>; // browser.input on the current page; refused unless the user is in control
  resource: (url: string) => Promise<DomResource>; // browser.resource
  listen: (listener: (batch: DomEventBatch) => void) => () => void; // browser.domEvent
  canAct: () => boolean; // the user is in control of the page
};

// The parts of rrweb's Replayer used here (tests use a stand-in).
export type ReplicaPlayer = Pick<Replayer, "iframe" | "wrapper" | "startLive" | "destroy" | "on" | "enableInteract"> & {
  addEvent: (event: RecordedEvent) => void;
  getMirror: () => { getNode: (id: number) => Node | null; getId: (node: Node | undefined | null) => number };
};
export type CreatePlayer = (root: HTMLElement) => Promise<ReplicaPlayer>;

export const createRrwebPlayer: CreatePlayer = async (root) => {
  const { Replayer } = await import("rrweb");
  // Live events arrive "in the past" and take the synchronous path, which skips the real DOM unless the virtual DOM is off (SP8 bug 1).
  const player = new Replayer([], { root, liveMode: true, useVirtualDom: false, UNSAFE_replayCanvas: false, mouseTail: false, showWarning: false, showDebug: false, triggerFocus: false });
  return Object.assign(player, {
    // The recorder's events are rrweb's own, passed through untouched apart from their URLs.
    addEvent: (event: RecordedEvent) => Replayer.prototype.addEvent.call(player, event as unknown as Parameters<Replayer["addEvent"]>[0]),
  });
};

export type DomLayout = "reflow" | "desktop";
export type DomMode = "off" | "waiting" | "live" | "pictures";
export type DomView = { mode: DomMode; layout: DomLayout; reason?: string };

// Decodes a batch: JSON, or gzip+base64 JSON. The raw size is what the 8 MB limit is about.
export async function decodeBatch(events: string | RecordedEvent[]): Promise<{ events: RecordedEvent[]; raw: number }> {
  if (Array.isArray(events)) return { events: events.filter(isEvent), raw: JSON.stringify(events).length };
  const text = events.trimStart().startsWith("[") ? events : await gunzip(events);
  const parsed: unknown = JSON.parse(text);
  if (!Array.isArray(parsed)) throw new Error("A DOM batch is not a list of events.");
  return { events: parsed.filter(isEvent), raw: text.length };
}
async function gunzip(base64: string): Promise<string> {
  const bytes = Uint8Array.from(atob(base64), (char) => char.charCodeAt(0));
  const stream = new Blob([bytes]).stream().pipeThrough(new DecompressionStream("gzip"));
  return new Response(stream).text();
}
function isEvent(value: unknown): value is RecordedEvent {
  return typeof value === "object" && value !== null && typeof (value as { type?: unknown }).type === "number"
    && typeof (value as { data?: unknown }).data === "object" && (value as { data?: unknown }).data !== null;
}
const num = (value: Json | undefined): number | undefined => typeof value === "number" && Number.isFinite(value) ? value : undefined;
const obj = (value: Json | undefined): JsonObject | undefined => typeof value === "object" && value !== null && !Array.isArray(value) ? value : undefined;

// ---- URLs: the phone loads nothing from the site ----

const PLACEHOLDER = "about:blank#tj-res-";
const ABSOLUTE = /^(?:https?:)?\/\//i;
const CSS_URL = /url\(\s*(['"]?)([^'")]*)\1\s*\)/gi;
// Attributes the replica would fetch from. `href` only where it loads something (not links people follow).
const URL_ATTRIBUTES = new Set(["src", "poster", "background", "data", "action", "formaction"]);
const HREF_FETCHED = new Set(["link", "image", "use", "feimage", "script"]);

// Every URL in a value, rewritten by `swap` (absolute URLs) or emptied (blob:/other origins' private URLs mean nothing here).
export function rewriteValue(value: string, kind: "url" | "srcset" | "css", swap: (url: string) => string): string {
  const one = (url: string): string => {
    const trimmed = url.trim();
    if (ABSOLUTE.test(trimmed)) return swap(trimmed.startsWith("//") ? `https:${trimmed}` : trimmed); // SP8 bug 7: protocol-relative
    if (/^(?:data:|about:|#|$)/i.test(trimmed)) return url;
    return `${PLACEHOLDER}none`; // relative (the recorder makes URLs absolute), blob: or another scheme: never fetched
  };
  if (kind === "url") return one(value);
  if (kind === "srcset") return value.split(/,\s+/).map((part) => { const [url, ...rest] = part.trim().split(/\s+/); return [one(url), ...rest].join(" "); }).join(", ");
  return value.replace(CSS_URL, (_match, quote: string, url: string) => `url(${quote}${one(url)}${quote})`).replace(/@import\s+(['"])([^'"]*)\1/gi, (_match, quote: string, url: string) => `@import ${quote}${one(url)}${quote}`);
}

function attributeKind(tag: string, name: string): "url" | "srcset" | "css" | null {
  const lower = name.toLowerCase();
  if (lower === "srcset" || lower === "imagesrcset") return "srcset";
  if (lower === "style" || lower === "_csstext") return "css";
  if (URL_ATTRIBUTES.has(lower)) return "url";
  if ((lower === "href" || lower === "xlink:href") && HREF_FETCHED.has(tag.toLowerCase())) return "url";
  return null;
}

// ---- The session ----

type Typing = { value: string; until: number };

export class DomSession {
  view: DomView = { mode: "off", layout: "reflow" };
  #ports: DomPorts;
  #createPlayer: CreatePlayer;
  #onChange: (view: DomView) => void;
  #root: HTMLElement | null = null;
  #player: ReplicaPlayer | null = null;
  #unlisten: (() => void) | undefined;
  #unsupported = false;
  #queue: Promise<void> = Promise.resolve(); // batches are applied one at a time, in arrival order
  #streamId: string | null = null;
  #expect: number | null = null; // the next seq; null until a snapshot starts the copy
  #resyncing = false;
  #pageViewport = { width: 1280, height: 800 };
  #box = { width: 0, height: 0 };
  #attached = new WeakSet<Document>();
  // Scroll ownership: the phone owns it while its gesture lasts and until the Mac has acknowledged the phone's last scroll by `seq`.
  #scrollSeq = 0;
  #scrollAcked = 0;
  #localUntil = 0;
  #lastLocal = 0;
  #held: (() => void) | null = null;
  #heldTimer: ReturnType<typeof setTimeout> | undefined;
  #typing = new Map<number, Typing>();
  // Resources: placeholder index per URL, blob URLs once fetched (oldest dropped past the cap), nodes still showing a placeholder.
  #slots = new Map<string, number>();
  #blobs = new Map<string, string>();
  #waiting = new Map<string, Set<number>>();
  #fetchQueue: string[] = [];
  #fetching = 0;
  #now: () => number;

  constructor(private readonly botId: string, ports: DomPorts, onChange: (view: DomView) => void, options: { createPlayer?: CreatePlayer; now?: () => number } = {}) {
    this.#ports = ports;
    this.#onChange = onChange;
    this.#createPlayer = options.createPlayer ?? createRrwebPlayer;
    this.#now = options.now ?? (() => performance.now());
  }

  get unsupported(): boolean { return this.#unsupported; }

  // Shows the copy in `root`. A daemon without the DOM lane (old, or a Windows PC) answers unknown_method: pictures, for good.
  async start(root: HTMLElement): Promise<void> {
    if (this.#unsupported || this.#unlisten) return;
    this.#root = root;
    this.#unlisten = this.#ports.listen((batch) => this.receive(batch));
    this.#set({ mode: "waiting", reason: undefined });
    try {
      await this.#ports.stream(true);
    } catch (error) {
      if (isUnknownMethod(error)) this.#unsupported = true;
      this.#fallback(this.#unsupported ? "unsupported" : "error");
    }
  }

  // Hidden, closed, private or back to pictures: the lane stops and the copy goes (a fresh snapshot comes with the next start).
  stop(mode: DomMode = "off", reason?: string): void {
    const listening = !!this.#unlisten;
    this.#unlisten?.();
    this.#unlisten = undefined;
    this.#reset();
    if (listening) void this.#ports.stream(false).catch(() => {});
    this.#set({ mode, reason });
  }

  setLayout(layout: DomLayout): void {
    this.#set({ layout });
    this.#fit();
  }
  // The size of the place the copy is shown in.
  resize(width: number, height: number): void {
    this.#box = { width, height };
    this.#fit();
  }

  receive(batch: DomEventBatch): void {
    if (batch.botId !== this.botId || !this.#unlisten) return;
    this.#queue = this.#queue.then(() => this.#apply(batch)).catch(() => this.#resync());
  }

  // Settles once every batch received so far is applied (tests).
  idle(): Promise<void> { return this.#queue; }
  player(): ReplicaPlayer | null { return this.#player; }

  async #apply(batch: DomEventBatch): Promise<void> {
    if (!this.#unlisten) return;
    if (batch.events === null) { // the lane ended
      // A private interaction or a closed page ends it: started again once the panel sees the page is back (not "ended").
      this.stop(batch.reason === "fallback" ? "pictures" : "off", batch.reason === "fallback" ? "fallback" : "ended");
      return;
    }
    const { events, raw } = await decodeBatch(batch.events);
    if (!this.#unlisten) return;
    const snapshotAt = events.findIndex((event) => event.type === FULL_SNAPSHOT);
    if (snapshotAt >= 0) {
      if (raw > SNAPSHOT_LIMIT) { this.#fallback("too-large"); return; }
      // A fresh player per snapshot, so a long session doesn't keep every event since the first page (rrweb keeps them all).
      const metaAt = events.findLastIndex((event, index) => event.type === META && index < snapshotAt);
      await this.#restart();
      this.#streamId = batch.streamId;
      this.#expect = batch.seq + 1;
      this.#resyncing = false;
      for (const event of events.slice(metaAt >= 0 ? metaAt : snapshotAt)) this.#feed(event);
      return;
    }
    if (batch.streamId === this.#streamId && this.#expect !== null && batch.seq < this.#expect) return; // already applied
    if (batch.streamId !== this.#streamId || batch.seq !== this.#expect) { this.#resync(); return; } // a gap: the copy is stale
    this.#expect = batch.seq + 1;
    for (const event of events) this.#feed(event);
  }

  // A batch was missed or failed: nothing more is applied until a fresh snapshot comes.
  #resync(): void {
    this.#expect = null;
    if (this.#resyncing || !this.#unlisten) return;
    this.#resyncing = true;
    void this.#ports.snapshot().catch(() => { this.#resyncing = false; });
  }

  #fallback(reason: string): void { this.stop("pictures", reason); }

  async #restart(): Promise<void> {
    this.#destroyPlayer();
    const root = this.#root;
    if (!root) return;
    const player = await this.#createPlayer(root);
    if (!this.#unlisten) { player.destroy(); return; }
    this.#player = player;
    player.on("fullsnapshot-rebuilded", () => { this.#secure(); this.#attachAll(); this.#fit(); this.#set({ mode: "live" }); });
    player.on("resize", (size) => {
      const { width, height } = (size ?? {}) as { width?: number; height?: number };
      if (width && height) { this.#pageViewport = { width, height }; this.#fit(); }
    });
    player.enableInteract();
    player.startLive(Date.now());
  }

  #destroyPlayer(): void {
    this.#player?.destroy();
    this.#player = null;
    this.#attached = new WeakSet();
    this.#typing.clear();
    this.#waiting.clear();
  }
  #reset(): void {
    this.#destroyPlayer();
    clearTimeout(this.#heldTimer);
    this.#held = null;
    this.#streamId = null;
    this.#expect = null;
    this.#resyncing = false;
    this.#queue = Promise.resolve();
  }

  // One event into the copy: its URLs swapped, scrolls held while the phone owns scrolling, typing kept while the user types.
  #feed(event: RecordedEvent): void {
    const player = this.#player;
    if (!player) return;
    const data = event.data;
    if (event.type === META) { const width = num(data.width), height = num(data.height); if (width && height) this.#pageViewport = { width, height }; }
    if (event.type === CUSTOM) {
      const payload = obj(data.payload);
      if (data.tag === "tj-fallback") { this.#fallback(typeof payload?.reason === "string" ? payload.reason : "recorder"); return; }
      if (data.tag === "tj-scroll-ack") { this.#scrollAcked = Math.max(this.#scrollAcked, num(payload?.seq) ?? 0); this.#release(); return; }
      if (data.tag === "anchor" && payload) { this.#remoteScroll(() => this.#applyAnchor(payload)); return; }
    }
    if (event.type === INCREMENTAL) {
      const source = num(data.source);
      if (source === SCROLL) {
        const target = player.getMirror().getNode(num(data.id) ?? -1);
        // The document's own scroll is applied here in desktop layout; in reflow the page's anchor says where to be.
        if (target?.nodeType === 9) {
          const x = num(data.x) ?? 0, y = num(data.y) ?? 0;
          if (this.view.layout === "desktop") this.#remoteScroll(() => (target as Document).defaultView?.scrollTo(x, y));
          return;
        }
        this.#remoteScroll(() => this.#add(event));
        return;
      }
      if (source === INPUT) {
        const id = num(data.id) ?? -1;
        const typing = this.#typing.get(id);
        if (typing) {
          if (data.text === typing.value || isMaskEcho(data.text, typing.value)) this.#typing.delete(id);
          if (this.#now() < typing.until) return; // the phone's own text stays while the user types
        }
      }
      if (source === CANVAS) return; // a script-less copy can't draw a canvas; B6 shows such regions as pictures
      if (source === VIEWPORT) { const width = num(data.width), height = num(data.height); if (width && height) this.#pageViewport = { width, height }; }
    }
    this.#add(event);
  }

  #add(event: RecordedEvent): void {
    const player = this.#player;
    if (!player) return;
    player.addEvent({ ...this.#rewrite(event), timestamp: Date.now() }); // applied now: the stream is live, not a recording
    if (event.type === INCREMENTAL && num(event.data.source) === MUTATION) this.#attachAll();
  }

  // ---- URLs ----

  #rewrite(event: RecordedEvent): RecordedEvent {
    const data = event.data;
    if (event.type === FULL_SNAPSHOT) return { ...event, data: { ...data, node: this.#rewriteNode(data.node, "") } };
    if (event.type !== INCREMENTAL) return event;
    const source = num(data.source);
    if (source === MUTATION) {
      const adds = Array.isArray(data.adds) ? data.adds.map((add) => { const a = obj(add); return a ? { ...a, node: this.#rewriteNode(a.node, "") } : add; }) : data.adds;
      const attributes = Array.isArray(data.attributes) ? data.attributes.map((change) => this.#rewriteAttributeChange(change)) : data.attributes;
      const texts = Array.isArray(data.texts) ? data.texts.map((change) => this.#rewriteText(change)) : data.texts;
      return { ...event, data: { ...data, adds: adds ?? null, attributes: attributes ?? null, texts: texts ?? null } };
    }
    if (source === STYLE_RULE && Array.isArray(data.adds)) {
      return { ...event, data: { ...data, adds: data.adds.map((add) => { const a = obj(add); return a && typeof a.rule === "string" ? { ...a, rule: rewriteValue(a.rule, "css", (url) => this.#swap(url, -1)) } : add; }) } };
    }
    if (source === STYLE_DECLARATION) {
      const set = obj(data.set);
      if (set && typeof set.value === "string") return { ...event, data: { ...data, set: { ...set, value: rewriteValue(set.value, "css", (url) => this.#swap(url, -1)) } } };
    }
    return event;
  }

  #rewriteNode(node: Json | undefined, parentTag: string): Json {
    const n = obj(node);
    if (!n) return node ?? null;
    const id = num(n.id) ?? -1;
    const tag = typeof n.tagName === "string" ? n.tagName : "";
    let next: JsonObject = n;
    const attributes = obj(n.attributes);
    if (attributes) next = { ...next, attributes: this.#rewriteAttributes(tag, attributes, id) };
    if (typeof n.textContent === "string" && (n.isStyle === true || parentTag.toLowerCase() === "style")) next = { ...next, textContent: rewriteValue(n.textContent, "css", (url) => this.#swap(url, id)) };
    if (Array.isArray(n.childNodes)) next = { ...next, childNodes: n.childNodes.map((child) => this.#rewriteNode(child, tag)) };
    return next;
  }
  #rewriteAttributes(tag: string, attributes: JsonObject, id: number): JsonObject {
    const out: JsonObject = {};
    for (const [name, value] of Object.entries(attributes)) {
      const kind = attributeKind(tag, name);
      if (kind && typeof value === "string") out[name] = rewriteValue(value, kind, (url) => this.#swap(url, id));
      else if (kind === "css" && obj(value)) { // a style change recorded as properties
        const style: JsonObject = {};
        for (const [property, v] of Object.entries(obj(value)!)) style[property] = typeof v === "string" ? rewriteValue(v, "css", (url) => this.#swap(url, id)) : Array.isArray(v) && typeof v[0] === "string" ? [rewriteValue(v[0], "css", (url) => this.#swap(url, id)), ...v.slice(1)] : v;
        out[name] = style;
      } else out[name] = value;
    }
    return out;
  }
  #rewriteAttributeChange(change: Json): Json {
    const c = obj(change);
    const attributes = obj(c?.attributes);
    if (!c || !attributes) return change;
    const id = num(c.id) ?? -1;
    const node = this.#player?.getMirror().getNode(id);
    const tag = node && node.nodeType === 1 ? (node as Element).tagName : "img"; // unknown yet: treat src-like names as fetched
    return { ...c, attributes: this.#rewriteAttributes(tag, attributes, id) };
  }
  #rewriteText(change: Json): Json {
    const c = obj(change);
    if (!c || typeof c.value !== "string") return change;
    const id = num(c.id) ?? -1;
    const parent = this.#player?.getMirror().getNode(id)?.parentNode;
    if (!parent || parent.nodeName !== "STYLE") return change;
    return { ...c, value: rewriteValue(c.value, "css", (url) => this.#swap(url, id)) };
  }

  // The URL as the copy shows it: its blob URL once fetched, else a placeholder that loads nothing, swapped in when it arrives.
  #swap(url: string, nodeId: number): string {
    const blob = this.#blobs.get(url);
    if (blob) return blob;
    let slot = this.#slots.get(url);
    if (slot === undefined) { slot = this.#slots.size; this.#slots.set(url, slot); }
    let nodes = this.#waiting.get(url);
    if (!nodes) {
      nodes = new Set();
      this.#waiting.set(url, nodes);
      this.#fetchQueue.push(url);
      this.#pumpFetches();
    }
    if (nodeId >= 0) nodes.add(nodeId);
    return `${PLACEHOLDER}${slot}`;
  }
  #pumpFetches(): void {
    while (this.#fetching < RESOURCE_PARALLEL && this.#fetchQueue.length > 0) {
      const url = this.#fetchQueue.shift()!;
      this.#fetching++;
      void this.#ports.resource(url).then((resource) => this.#arrived(url, resource), () => this.#waiting.delete(url)).finally(() => {
        this.#fetching--;
        this.#pumpFetches();
      });
    }
  }
  #arrived(url: string, resource: DomResource): void {
    const bytes = Uint8Array.from(atob(resource.data), (char) => char.charCodeAt(0));
    const blob = URL.createObjectURL(new Blob([bytes], { type: resource.contentType })); // the real type (SP8 bug 8: SVG)
    this.#blobs.set(url, blob);
    if (this.#blobs.size > RESOURCE_CACHE) {
      const [oldest, old] = this.#blobs.entries().next().value!;
      this.#blobs.delete(oldest);
      URL.revokeObjectURL(old);
    }
    const nodes = this.#waiting.get(url);
    this.#waiting.delete(url);
    const placeholder = `${PLACEHOLDER}${this.#slots.get(url)}`;
    const mirror = this.#player?.getMirror();
    if (!nodes || !mirror) return;
    for (const id of nodes) {
      const node = mirror.getNode(id);
      if (!node) continue;
      if (node.nodeType === 1) {
        const element = node as Element;
        for (const attribute of [...element.attributes]) if (attribute.value.includes(placeholder)) element.setAttribute(attribute.name, attribute.value.split(placeholder).join(blob));
        if (element.tagName === "STYLE" && element.textContent?.includes(placeholder)) element.textContent = element.textContent.split(placeholder).join(blob);
      } else if (node.textContent?.includes(placeholder)) node.textContent = node.textContent.split(placeholder).join(blob);
    }
  }

  // ---- The replica's documents ----

  // A second wall behind the rewriting: the copy's documents may load only blobs and data, and never submit a form.
  #secure(): void {
    const doc = this.#player?.iframe.contentDocument;
    if (!doc?.head || doc.head.querySelector("meta[data-tj-csp]")) return;
    const meta = doc.createElement("meta");
    meta.httpEquiv = "Content-Security-Policy";
    meta.content = "default-src 'none'; img-src blob: data: about:; style-src 'unsafe-inline' blob: data:; font-src blob: data:; media-src blob: data:; frame-src 'self' about:; form-action 'none'";
    meta.setAttribute("data-tj-csp", "");
    doc.head.prepend(meta);
  }

  #fit(): void {
    const player = this.#player;
    if (!player || this.#box.width <= 0) return;
    const { iframe, wrapper } = player;
    const { width, height } = this.#box;
    if (this.view.layout === "reflow") { // the site's own responsive CSS lays it out at the phone's width
      iframe.width = String(width); iframe.height = String(height);
      wrapper.style.transform = "none";
    } else { // the Mac's layout, scaled to fit; pinch to read
      const scale = width / this.#pageViewport.width;
      iframe.width = String(this.#pageViewport.width); iframe.height = String(Math.round(height / scale));
      wrapper.style.transform = `scale(${scale})`;
    }
    wrapper.style.transformOrigin = "0 0";
    iframe.style.width = `${iframe.width}px`; iframe.style.height = `${iframe.height}px`;
    iframe.style.display = "block";
  }

  #attachAll(): void {
    const doc = this.#player?.iframe.contentDocument;
    if (!doc) return;
    this.#attach(doc);
    for (const frame of doc.querySelectorAll("iframe")) if (frame.contentDocument) this.#attach(frame.contentDocument);
  }
  #attach(doc: Document): void {
    if (this.#attached.has(doc)) return;
    this.#attached.add(doc);
    const win = doc.defaultView;
    // The copy never acts by itself: links, labels, checkboxes and submit buttons all go to the page as a tap on the same node.
    doc.addEventListener("click", (event) => {
      event.preventDefault();
      const target = event.target as Node | null;
      const element = target?.nodeType === 1 ? target as Element : target?.parentElement;
      const nodeId = element ? this.#player?.getMirror().getId(element) ?? -1 : -1;
      if (!element || nodeId < 0) return;
      const box = element.getBoundingClientRect();
      const fraction = (offset: number, size: number): number => size > 0 ? Math.min(1, Math.max(0, offset / size)) : 0.5;
      this.#send({ kind: "tap", nodeId, fx: fraction(event.clientX - box.left, box.width), fy: fraction(event.clientY - box.top, box.height) });
    }, true);
    doc.addEventListener("keydown", (event) => {
      const tag = (event.target as Element | null)?.tagName;
      if ((event.key === "Enter" && tag !== "TEXTAREA") || event.key === "Tab") {
        event.preventDefault();
        this.#send({ kind: "key", action: "down", key: event.key });
        this.#send({ kind: "key", action: "up", key: event.key });
      }
    }, true);
    // Typing echoes in the copy's field at once; the change goes to the page as deletions then the new text (IME: once composed).
    const before = new WeakMap<EventTarget, string>();
    doc.addEventListener("beforeinput", (event) => { const field = event.target as HTMLInputElement; if (typeof field.value === "string" && !before.has(field)) before.set(field, field.value); }, true);
    doc.addEventListener("input", (event) => {
      const field = event.target as HTMLInputElement;
      if (typeof field.value !== "string" || (event as InputEvent).isComposing || !this.#ports.canAct()) return;
      const old = before.get(field) ?? "";
      before.delete(field);
      if (field.tagName === "SELECT" || field.type === "checkbox" || field.type === "radio") return; // a tap carried it
      const nodeId = this.#player?.getMirror().getId(field) ?? -1;
      if (nodeId < 0) return;
      const edit = textEdit(old, field.value);
      this.#typing.set(nodeId, { value: field.value, until: this.#now() + TYPING_ECHO_MS });
      for (let i = 0; i < edit.deleted; i++) { this.#send({ kind: "key", action: "down", key: "Backspace" }); this.#send({ kind: "key", action: "up", key: "Backspace" }); }
      if (edit.text) this.#send({ kind: "text", text: edit.text });
    }, true);
    doc.addEventListener("compositionend", (event) => event.target?.dispatchEvent(new Event("input", { bubbles: true })), true);
    // Scrolling stays on the phone; where it ends goes to the page, and the page's scrolls wait while the phone owns scrolling.
    for (const name of ["touchstart", "touchmove", "wheel"]) doc.addEventListener(name, () => { this.#localUntil = this.#now() + SCROLL_HOLD_MS; }, { passive: true, capture: true });
    let trailing: ReturnType<typeof setTimeout> | undefined;
    let lastSent = 0;
    win?.addEventListener("scroll", () => {
      if (this.#now() >= this.#localUntil) return; // the page's scroll, applied here
      this.#localUntil = this.#now() + SCROLL_HOLD_MS;
      const go = (): void => { lastSent = this.#now(); this.#sendScroll(doc); };
      clearTimeout(trailing);
      if (this.#now() - lastSent > 50) go(); else trailing = setTimeout(go, 60);
    }, { passive: true });
  }

  #sendScroll(doc: Document): void {
    const win = doc.defaultView;
    const player = this.#player;
    if (!win || !player) return;
    const seq = ++this.#scrollSeq;
    this.#lastLocal = this.#now();
    const top = doc === player.iframe.contentDocument;
    const frameId = top ? undefined : player.getMirror().getId(win.frameElement);
    if (this.view.layout === "reflow") { // positions differ between layouts: the page scrolls to the same element, at the same fraction
      const anchor = anchorOf(doc);
      if (anchor) { const nodeId = player.getMirror().getId(anchor.element); if (nodeId >= 0) { this.#send({ kind: "scroll", nodeId, frac: anchor.frac, x: 0, y: 0, seq }); return; } }
    }
    this.#send({ kind: "scroll", nodeId: frameId, x: Math.max(0, Math.round(win.scrollX)), y: Math.max(0, Math.round(win.scrollY)), seq });
  }

  #phoneOwnsScroll(): boolean {
    const now = this.#now();
    return now < this.#localUntil || (this.#scrollAcked < this.#scrollSeq && now - this.#lastLocal < SCROLL_ACK_WAIT_MS);
  }
  // The page's latest scroll, kept while the phone owns scrolling and applied once it lets go, so the two never stay apart.
  #remoteScroll(apply: () => void): void {
    if (!this.#phoneOwnsScroll()) { apply(); return; }
    this.#held = apply;
    this.#release();
  }
  #release(): void {
    clearTimeout(this.#heldTimer);
    if (!this.#held) return;
    if (!this.#phoneOwnsScroll()) { const apply = this.#held; this.#held = null; apply(); return; }
    const wait = Math.max(20, Math.min(this.#localUntil - this.#now(), SCROLL_ACK_WAIT_MS) + 5);
    this.#heldTimer = setTimeout(() => this.#release(), wait);
  }
  #applyAnchor(anchor: JsonObject): void {
    const doc = this.#player?.iframe.contentDocument;
    const win = doc?.defaultView;
    if (!doc || !win) return;
    if (this.view.layout === "desktop") { const x = num(anchor.x), y = num(anchor.y); if (x !== undefined && y !== undefined) win.scrollTo(x, y); return; }
    const node = this.#player?.getMirror().getNode(num(anchor.id) ?? -1);
    if (!node || node.nodeType !== 1) return;
    const box = (node as Element).getBoundingClientRect();
    win.scrollTo(0, win.scrollY + box.top + (num(anchor.frac) ?? 0) * box.height);
  }

  #send(input: DomInput): void {
    if (!this.#ports.canAct()) return;
    void this.#ports.input(input).catch(() => {});
  }

  #set(patch: Partial<DomView>): void {
    const next = { ...this.view, ...patch };
    if (next.mode === this.view.mode && next.layout === this.view.layout && next.reason === this.view.reason) return;
    this.view = next;
    this.#onChange(next);
  }
}

// The change from `before` to `after` as the page would type it: `deleted` characters backspaced, then `text` inserted.
export function textEdit(before: string, after: string): { deleted: number; text: string } {
  let start = 0;
  while (start < before.length && start < after.length && before[start] === after[start]) start++;
  let end = 0;
  while (end < before.length - start && end < after.length - start && before[before.length - 1 - end] === after[after.length - 1 - end]) end++;
  return { deleted: before.length - start - end, text: after.slice(start, after.length - end) };
}

// A masked field comes back as one * per character (B5a masks before the event is built).
const isMaskEcho = (text: Json | undefined, value: string): boolean => typeof text === "string" && text.length === value.length && /^\*+$/.test(text);

// The element at the top of the view, skipping fixed and sticky bars, and how far down it the view starts.
function anchorOf(doc: Document): { element: Element; frac: number } | null {
  const win = doc.defaultView;
  if (!win) return null;
  let element = doc.elementFromPoint(Math.round(win.innerWidth / 3), 4);
  for (let guard = 0; element && guard < 20; guard++) {
    const position = win.getComputedStyle(element).position;
    if (position !== "fixed" && position !== "sticky") break;
    element = element.parentElement;
  }
  if (!element) return null;
  const box = element.getBoundingClientRect();
  return { element, frac: box.height > 0 ? -box.top / box.height : 0 };
}

function isUnknownMethod(error: unknown): boolean {
  return typeof error === "object" && error !== null && (error as { code?: unknown }).code === "unknown_method";
}
