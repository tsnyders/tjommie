// @vitest-environment happy-dom
import { afterEach, describe, expect, it, vi } from "vitest";
import type { BrowserDomEvent, BrowserMirrorInput } from "@tjommie/protocol";
import { DomSession, rewriteValue, SNAPSHOT_LIMIT, textEdit, type DomPorts, type RecordedEvent, type ReplicaPlayer } from "./dom-session";

// A stand-in for rrweb's Replayer: the copy is the test's own document, and the events it was given are kept in order.
type FakePlayer = ReplicaPlayer & { events: RecordedEvent[]; destroyed: boolean };
function fakePlayer(nodes: Map<number, Node>): FakePlayer {
  const handlers = new Map<string, (payload?: unknown) => void>();
  const iframe = { contentDocument: document, width: "", height: "", style: {} } as unknown as HTMLIFrameElement;
  const player = {
    iframe,
    wrapper: document.createElement("div"),
    events: [] as RecordedEvent[],
    destroyed: false,
    startLive: () => {},
    enableInteract: () => {},
    destroy: () => { player.destroyed = true; },
    on: (name: string, handler: (payload?: unknown) => void) => { handlers.set(name, handler); return player; },
    addEvent: (event: RecordedEvent) => {
      player.events.push(event);
      if (event.type === 2) handlers.get("fullsnapshot-rebuilded")?.();
    },
    getMirror: () => ({
      getNode: (id: number) => nodes.get(id) ?? null,
      getId: (node: Node | undefined | null) => [...nodes].find(([, n]) => n === node)?.[0] ?? -1,
    }),
  };
  return player as unknown as FakePlayer;
}

const meta = (): RecordedEvent => ({ type: 4, data: { href: "https://example.com/", width: 1280, height: 800 }, timestamp: 1 });
const snapshot = (children: RecordedEvent["data"][] = []): RecordedEvent => ({ type: 2, data: { node: { type: 0, id: 1, childNodes: children }, initialOffset: { top: 0, left: 0 } }, timestamp: 2 });
const mutation = (text: string): RecordedEvent => ({ type: 3, data: { source: 0, adds: [], removes: [], texts: [{ id: 2, value: text }], attributes: [] }, timestamp: 3 });
const typed = (id: number, text: string): RecordedEvent => ({ type: 3, data: { source: 5, id, text, isChecked: false }, timestamp: 3 });
const custom = (tag: string, payload: RecordedEvent["data"]): RecordedEvent => ({ type: 5, data: { tag, payload }, timestamp: 3 });

let sessions: DomSession[] = [];
afterEach(() => { for (const session of sessions) session.stop(); sessions = []; vi.restoreAllMocks(); document.body.innerHTML = ""; });

function setup(options: { streamError?: unknown; nodes?: Map<number, Node> } = {}) {
  const nodes = options.nodes ?? new Map<number, Node>([[1, document]]);
  const players: FakePlayer[] = [];
  const inputs: BrowserMirrorInput[] = [];
  const acks: number[] = [];
  const calls: string[] = [];
  const resources: { url: string; resolve: (data: string) => void }[] = [];
  let listener: ((batch: BrowserDomEvent) => void) | undefined;
  let clock = 1000;
  const ports: DomPorts = {
    stream: async (on) => { calls.push(`stream:${on}`); if (on && options.streamError) throw options.streamError; },
    snapshot: async () => { calls.push("snapshot"); },
    ack: async (seq) => { acks.push(seq); },
    input: async (input) => { inputs.push(input); },
    resource: (url) => new Promise((resolve) => resources.push({ url, resolve: (data) => resolve({ contentType: "image/png", data }) })),
    listen: (fn) => { listener = fn; return () => { listener = undefined; }; },
    canAct: () => true,
  };
  const views: string[] = [];
  const session = new DomSession("b1", ports, (view) => views.push(view.mode), {
    createPlayer: async () => { const player = fakePlayer(nodes); players.push(player); return player; },
    now: () => clock,
  });
  sessions.push(session);
  const send = async (seq: number, events: RecordedEvent[], extra: Partial<BrowserDomEvent> = {}) => {
    const snapshot = events.some((event) => event.type === 2);
    listener?.({ botId: "b1", streamId: "s1", seq, snapshot, events, ...extra });
    await session.idle();
  };
  return { session, players, inputs, acks, calls, resources, views, send, nodes, tick: (ms: number) => { clock += ms; } };
}

describe("ordering by seq", () => {
  it("applies batches in seq order and drops repeats", async () => {
    const t = setup();
    await t.session.start(document.body);
    await t.send(1, [meta(), snapshot()]);
    await t.send(2, [mutation("a")]);
    await t.send(2, [mutation("a again")]);
    await t.send(3, [mutation("b")]);
    expect(t.players).toHaveLength(1);
    expect(t.players[0].events.map((event) => event.type)).toEqual([4, 2, 3, 3]);
    expect(t.players[0].events.slice(2).map((event) => (event.data.texts as { value: string }[])[0].value)).toEqual(["a", "b"]);
    expect(t.session.view.mode).toBe("live");
  });

  it("ignores another bot's batches", async () => {
    const t = setup();
    await t.session.start(document.body);
    await t.send(1, [meta(), snapshot()], { botId: "other" });
    expect(t.players).toHaveLength(0);
  });

  it("acknowledges every batch, applied or not", async () => {
    const t = setup();
    await t.session.start(document.body);
    await t.send(1, [meta(), snapshot()]);
    await t.send(1, [mutation("repeat")]);
    await t.send(5, [mutation("gap")]);
    expect(t.acks).toEqual([1, 1, 5]);
  });
});

describe("resync on gaps", () => {
  it("asks for a snapshot on a gap and applies nothing until it comes", async () => {
    const t = setup();
    await t.session.start(document.body);
    await t.send(1, [meta(), snapshot()]);
    await t.send(3, [mutation("after a gap")]);
    expect(t.calls.filter((call) => call === "snapshot")).toHaveLength(1);
    await t.send(4, [mutation("still stale")]);
    expect(t.calls.filter((call) => call === "snapshot")).toHaveLength(1); // one request per gap
    expect(t.players[0].events).toHaveLength(2);
    await t.send(5, [meta(), snapshot()]);
    await t.send(6, [mutation("fresh")]);
    expect(t.players[1].events.map((event) => event.type)).toEqual([4, 2, 3]);
  });

  it("treats a new stream without a snapshot as a gap", async () => {
    const t = setup();
    await t.session.start(document.body);
    await t.send(1, [meta(), snapshot()]);
    await t.send(2, [mutation("other stream")], { streamId: "s2" });
    expect(t.calls).toContain("snapshot");
    expect(t.players[0].events).toHaveLength(2);
  });
});

describe("a fresh player per snapshot", () => {
  it("destroys the old player and starts a new one on each full snapshot", async () => {
    const t = setup();
    await t.session.start(document.body);
    await t.send(1, [meta(), snapshot()]);
    await t.send(2, [meta(), snapshot()]);
    expect(t.players).toHaveLength(2);
    expect(t.players[0].destroyed).toBe(true);
    expect(t.players[1].destroyed).toBe(false);
    expect(t.session.player()).toBe(t.players[1]);
  });
});

describe("no site requests", () => {
  it("swaps absolute URLs for placeholders and puts the fetched blob in", async () => {
    const image = document.createElement("img");
    const t = setup({ nodes: new Map<number, Node>([[1, document], [5, image]]) });
    vi.spyOn(URL, "createObjectURL").mockReturnValue("blob:local/1");
    await t.session.start(document.body);
    await t.send(1, [meta(), snapshot([{ type: 2, id: 5, tagName: "img", attributes: { src: "//cdn.example.com/a.png", alt: "x" }, childNodes: [] }])]);
    const sent = t.players[0].events[1].data.node as { childNodes: { attributes: { src: string; alt: string } }[] };
    expect(sent.childNodes[0].attributes).toEqual({ src: "about:blank#tj-res-0", alt: "x" });
    expect(t.resources.map((resource) => resource.url)).toEqual(["https://cdn.example.com/a.png"]);
    image.setAttribute("src", "about:blank#tj-res-0");
    t.resources[0].resolve("AAAA");
    await vi.waitFor(() => expect(image.getAttribute("src")).toBe("blob:local/1"));
  });

  it("rewrites srcset and CSS, and never fetches blob: or relative URLs", () => {
    const swap = (url: string) => `X(${url})`;
    expect(rewriteValue("https://a/1.png 1x, https://a/2.png 2x", "srcset", swap)).toBe("X(https://a/1.png) 1x, X(https://a/2.png) 2x");
    expect(rewriteValue("background: url('https://a/b.png')", "css", swap)).toBe("background: url('X(https://a/b.png)')");
    expect(rewriteValue("blob:https://a/123", "url", swap)).toBe("about:blank#tj-res-none");
    expect(rewriteValue("data:image/png;base64,AA", "url", swap)).toBe("data:image/png;base64,AA");
  });
});

describe("scroll ownership by seq", () => {
  it("sends the phone layout's scroll as a fraction of the range", async () => {
    const t = setup();
    await t.session.start(document.body);
    await t.send(1, [meta(), snapshot()]);
    document.dispatchEvent(new Event("touchstart"));
    window.dispatchEvent(new Event("scroll"));
    expect(t.inputs[0]).toMatchObject({ kind: "scroll", x: 0, y: 0, seq: 1 });
    expect(typeof (t.inputs[0] as { frac?: number }).frac).toBe("number");
  });

  it("holds the page's scrolls until the Mac acknowledges the phone's last scroll", async () => {
    const t = setup();
    const scrollTo = vi.spyOn(window, "scrollTo").mockImplementation(() => {});
    await t.session.start(document.body);
    t.session.setLayout("desktop");
    await t.send(1, [meta(), snapshot()]);
    document.dispatchEvent(new Event("touchstart"));
    window.dispatchEvent(new Event("scroll"));
    expect(t.inputs).toEqual([{ kind: "scroll", nodeId: undefined, frac: undefined, x: 0, y: 0, seq: 1 }]);
    await t.send(2, [custom("anchor", { x: 0, y: 900 })]);
    expect(scrollTo).not.toHaveBeenCalled(); // the phone owns scrolling
    t.tick(600); // the gesture is over, but the Mac hasn't caught up with seq 1 yet
    await t.send(3, [custom("anchor", { x: 0, y: 950 })]);
    await t.send(4, [custom("tj-scroll-ack", { seq: 0 })]);
    expect(scrollTo).not.toHaveBeenCalled();
    await t.send(5, [custom("tj-scroll-ack", { seq: 1 })]);
    expect(scrollTo).toHaveBeenCalledTimes(1); // only the latest held scroll
    expect(scrollTo).toHaveBeenLastCalledWith(0, 950);
    await t.send(6, [custom("anchor", { x: 0, y: 1000 })]);
    expect(scrollTo).toHaveBeenLastCalledWith(0, 1000); // the page owns scrolling again
  });
});

describe("local echo for typing", () => {
  it("sends the edit and keeps the phone's text while the user types", async () => {
    const field = document.createElement("input");
    document.body.append(field);
    const t = setup({ nodes: new Map<number, Node>([[1, document], [7, field]]) });
    await t.session.start(document.body);
    await t.send(1, [meta(), snapshot()]);
    field.value = "ab";
    field.dispatchEvent(new Event("input", { bubbles: true }));
    expect(t.inputs).toEqual([{ kind: "text", text: "ab" }]);
    await t.send(2, [typed(7, "a")]); // the page is behind: not applied over the phone's text
    expect(t.players[0].events).toHaveLength(2);
    t.tick(900);
    await t.send(3, [typed(7, "abc")]); // typing ended: the page's value wins again
    expect(t.players[0].events).toHaveLength(3);
  });

  it("sends deletions as Backspace and counts a masked echo as a match", async () => {
    const field = document.createElement("input");
    document.body.append(field);
    const t = setup({ nodes: new Map<number, Node>([[1, document], [7, field]]) });
    await t.session.start(document.body);
    await t.send(1, [meta(), snapshot()]);
    field.value = "abc";
    field.dispatchEvent(new Event("beforeinput", { bubbles: true }));
    field.value = "ab";
    field.dispatchEvent(new Event("input", { bubbles: true }));
    expect(t.inputs).toEqual([{ kind: "key", action: "down", key: "Backspace" }, { kind: "key", action: "up", key: "Backspace" }]);
    await t.send(2, [typed(7, "**")]);
    t.tick(900);
    await t.send(3, [typed(7, "***")]);
    expect(t.players[0].events).toHaveLength(3);
    expect(textEdit("hello", "help!")).toEqual({ deleted: 2, text: "p!" });
  });
});

describe("fallback to pictures", () => {
  it("falls back on a snapshot over 8 MB", async () => {
    const t = setup();
    await t.session.start(document.body);
    const big = "x".repeat(SNAPSHOT_LIMIT);
    await t.send(1, [meta(), snapshot([{ type: 3, id: 2, textContent: big }])]);
    expect(t.session.view).toMatchObject({ mode: "pictures", reason: "too-large" });
    expect(t.calls).toContain("stream:false");
    expect(t.players).toHaveLength(0);
  });

  it("falls back when the recorder reports an error", async () => {
    const t = setup();
    await t.session.start(document.body);
    await t.send(1, [meta(), snapshot()]);
    await t.send(2, [custom("tj-fallback", { reason: "recorder" })]);
    expect(t.session.view).toMatchObject({ mode: "pictures", reason: "recorder" });
    expect(t.players[0].destroyed).toBe(true);
  });

  it("stops when the lane ends, but not on the pictures' own end while waiting for the copy", async () => {
    const t = setup();
    await t.session.start(document.body);
    t.session.ended();
    expect(t.session.view.mode).toBe("waiting");
    await t.send(1, [meta(), snapshot()]);
    t.session.ended();
    expect(t.session.view).toMatchObject({ mode: "off", reason: "ended" });
  });

  it("keeps pictures for a daemon without the DOM lane", async () => {
    const t = setup({ streamError: Object.assign(new Error("unknown_method: browser.stream kind"), { code: "unknown_method" }) });
    await t.session.start(document.body);
    expect(t.session.unsupported).toBe(true);
    expect(t.session.view).toMatchObject({ mode: "pictures", reason: "unsupported" });
    await t.session.start(document.body);
    expect(t.calls.filter((call) => call === "stream:true")).toHaveLength(1); // never asked again
  });
});
