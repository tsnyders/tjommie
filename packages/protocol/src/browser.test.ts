import { describe, expect, it } from "vitest";
import { browserEvents, browserMacEvents, browserMacMethods, browserMethods } from "./browser.ts";

const target = { botId: "b1", generation: "generation", pageId: "page" };
describe("browser wire bounds", () => {
  it("requires a page and session generation for input", () => {
    expect(browserMethods["browser.input"].params.safeParse({ botId: "b1", input: { kind: "text", text: "hello" } }).success).toBe(false);
    expect(browserMethods["browser.input"].params.parse({ ...target, input: { kind: "key", action: "down", key: "Control" } })).toMatchObject(target);
  });
  it("rejects nonfinite and oversized coordinate and viewport payloads", () => {
    for (const x of [-1, Infinity, NaN, 5000]) expect(browserMethods["browser.input"].params.safeParse({ ...target, input: { kind: "mouse", action: "down", x, y: 0 } }).success).toBe(false);
    expect(browserMethods["browser.resize"].params.safeParse({ ...target, width: 100_000, height: 900 }).success).toBe(false);
    expect(browserMethods["browser.input"].params.safeParse({ ...target, input: { kind: "text", text: "x".repeat(100_001) } }).success).toBe(false);
  });
  it("keeps frame cursors, CSS viewport dimensions and input layout fences on the wire", () => {
    expect(browserMethods["browser.frame"].params.parse({ botId: "b1", after: { streamId: "stream", sequence: 3 } })).toHaveProperty("after", { streamId: "stream", sequence: 3 });
    expect(browserMethods["browser.input"].params.parse({ ...target, viewportRevision: 4, input: { kind: "text", text: "hello" } })).toHaveProperty("viewportRevision", 4);
    expect(browserMethods["browser.input"].params.safeParse({ ...target, viewportRevision: -1, input: { kind: "text", text: "hello" } }).success).toBe(false);
    const result = browserMethods["browser.frame"].result.parse({ state: { botId: "b1", generation: "generation", control: "bot", activePageId: "page", tabs: [], dialog: null, revision: 7, viewportRevision: 4, busy: true }, frame: { data: "image", mime: "image/jpeg", width: 1280, height: 800, viewportWidth: 2560, viewportHeight: 1600, pageId: "page", viewportRevision: 4, streamId: "stream", sequence: 3 } });
    expect(result.frame).toMatchObject({ width: 1280, viewportWidth: 2560, viewportRevision: 4 });
    expect(result.state).toMatchObject({ revision: 7, busy: true });
  });
});

const frame = { data: "image", mime: "image/jpeg", width: 1280, height: 800, viewportWidth: 1280, viewportHeight: 800, pageId: "page", viewportRevision: 4, streamId: "stream", sequence: 9 };
describe("browser live stream wire", () => {
  it("turns the stream on or off for a bot, with an optional frame rate cap of 1 to 60", () => {
    expect(browserMethods["browser.stream"].params.parse({ botId: "b1", on: true })).toEqual({ botId: "b1", on: true });
    expect(browserMethods["browser.stream"].params.parse({ botId: "b1", on: true, maxFps: 60 })).toHaveProperty("maxFps", 60);
    for (const maxFps of [0, 61, 29.5, -1]) expect(browserMethods["browser.stream"].params.safeParse({ botId: "b1", on: true, maxFps }).success).toBe(false);
    for (const params of [{ botId: "b1" }, { botId: "", on: true }, { botId: "b1", on: "yes" }]) expect(browserMethods["browser.stream"].params.safeParse(params).success).toBe(false);
  });
  it("answers a stream request with the browser state, as every browser method does", () => {
    const state = { botId: "b1", generation: "generation", control: "bot", activePageId: "page", tabs: [], dialog: null, privateActive: false };
    expect(browserMethods["browser.stream"].result.parse(state)).toMatchObject({ botId: "b1", privateActive: false });
  });
  it("acknowledges a frame by bot and sequence", () => {
    expect(browserMethods["browser.streamAck"].params.parse({ botId: "b1", sequence: 9 })).toEqual({ botId: "b1", sequence: 9 });
    for (const sequence of [-1, 1.5, "9"]) expect(browserMethods["browser.streamAck"].params.safeParse({ botId: "b1", sequence }).success).toBe(false);
    expect(browserMethods["browser.streamAck"].params.safeParse({ sequence: 9 }).success).toBe(false);
    expect(browserMethods["browser.streamAck"].result.parse({})).toEqual({});
  });
  it("carries a frame with its stream id and ends the stream with a null frame", () => {
    expect(browserEvents["browser.streamFrame"].parse({ botId: "b1", frame })).toMatchObject({ botId: "b1", frame: { streamId: "stream", sequence: 9 } });
    expect(browserEvents["browser.streamFrame"].parse({ botId: "b1", frame: null })).toEqual({ botId: "b1", frame: null });
    expect(browserEvents["browser.streamFrame"].safeParse({ botId: "b1" }).success).toBe(false);
    const { streamId: _streamId, ...unnamed } = frame;
    expect(browserEvents["browser.streamFrame"].safeParse({ botId: "b1", frame: unnamed }).success).toBe(false);
    expect(browserEvents["browser.streamFrame"].safeParse({ botId: "b1", frame: { ...frame, mime: "image/png" } }).success).toBe(false);
  });
});

describe("the phone page mirror wire (a Mac daemon)", () => {
  const input = browserMacMethods["browser.input"].params;
  it("takes taps, drags and scrolls on replica nodes, and every input the base takes", () => {
    expect(input.parse({ ...target, input: { kind: "tap", nodeId: 42, fx: 0.5, fy: 1 } })).toHaveProperty("input.nodeId", 42);
    expect(input.parse({ ...target, input: { kind: "pointer", nodeId: 7, phase: "move", fx: 0, fy: 0.25 } })).toHaveProperty("input.phase", "move");
    expect(input.parse({ ...target, input: { kind: "scroll", x: 0, y: 1200, seq: 3 } })).toHaveProperty("input.seq", 3);
    expect(input.parse({ ...target, input: { kind: "scroll", nodeId: 9, frac: 0.4, x: -20, y: 30, seq: 4 } })).toHaveProperty("input.frac", 0.4);
    expect(input.parse({ ...target, input: { kind: "text", text: "hello" } })).toHaveProperty("input.text", "hello");
    for (const bad of [
      { kind: "tap", nodeId: -1, fx: 0, fy: 0 }, { kind: "tap", nodeId: 1.5, fx: 0, fy: 0 }, { kind: "tap", nodeId: 1, fx: 1.01, fy: 0 },
      { kind: "tap", nodeId: 1, fx: NaN, fy: 0 }, { kind: "pointer", nodeId: 1, phase: "drag", fx: 0, fy: 0 }, { kind: "scroll", x: 0, y: 0 },
      { kind: "scroll", x: Infinity, y: 0, seq: 1 }, { kind: "scroll", x: 0, y: 0, seq: 1, frac: 2 },
    ]) expect(input.safeParse({ ...target, input: bad }).success).toBe(false);
    // Every daemon's schema still refuses them: a Windows PC answers bad_params.
    expect(browserMethods["browser.input"].params.safeParse({ ...target, input: { kind: "tap", nodeId: 1, fx: 0, fy: 0 } }).success).toBe(false);
  });
  it("asks for the DOM stream by kind; pictures when left out", () => {
    const stream = browserMacMethods["browser.stream"].params;
    expect(stream.parse({ botId: "b1", on: true, kind: "dom" })).toEqual({ botId: "b1", on: true, kind: "dom" });
    expect(stream.parse({ botId: "b1", on: true })).toEqual({ botId: "b1", on: true });
    expect(stream.safeParse({ botId: "b1", on: true, kind: "video" }).success).toBe(false);
  });
  it("acknowledges DOM batches and region pictures", () => {
    const ack = browserMacMethods["browser.streamAck"].params;
    expect(ack.parse({ botId: "b1", sequence: 4, kind: "dom" })).toHaveProperty("kind", "dom");
    expect(ack.parse({ botId: "b1", sequence: 2, kind: "region", regionId: "r1" })).toHaveProperty("regionId", "r1");
    expect(ack.parse({ botId: "b1", sequence: 9 })).toEqual({ botId: "b1", sequence: 9 });
    expect(ack.safeParse({ botId: "b1", sequence: 2, kind: "region", regionId: "" }).success).toBe(false);
  });
  it("asks for a snapshot and fetches only bounded resources", () => {
    expect(browserMacMethods["browser.domSnapshot"].params.parse({ botId: "b1" })).toEqual({ botId: "b1" });
    const resource = browserMacMethods["browser.resource"];
    expect(resource.params.safeParse({ botId: "b1", url: `https://example.test/${"a".repeat(8192)}` }).success).toBe(false);
    expect(resource.params.safeParse({ botId: "b1", url: "" }).success).toBe(false);
    expect(resource.result.parse({ contentType: "image/png", data: "aGk=" })).toEqual({ contentType: "image/png", data: "aGk=" });
    expect(resource.result.safeParse({ contentType: "image/png", data: "not base64!" }).success).toBe(false);
  });
  it("carries DOM batches in order and region pictures that a null removes", () => {
    const batch = { botId: "b1", streamId: "s1", seq: 0, snapshot: true, events: [{ type: 4, timestamp: 1, data: { href: "https://example.test/" } }, { type: 2, timestamp: 2, data: {} }] };
    expect(browserMacEvents["browser.domEvent"].parse(batch)).toEqual(batch);
    expect(browserMacEvents["browser.domEvent"].safeParse({ ...batch, events: [{ timestamp: 1 }] }).success).toBe(false);
    expect(browserMacEvents["browser.domEvent"].safeParse({ ...batch, snapshot: undefined }).success).toBe(false);
    const region = { botId: "b1", streamId: "s1", regionId: "r1", nodeId: 12, seq: 3, rect: { x: -4, y: 10, width: 300, height: 150 }, width: 600, height: 300, jpeg: "aGk=" };
    expect(browserMacEvents["browser.regionFrame"].parse(region)).toEqual(region);
    expect(browserMacEvents["browser.regionFrame"].parse({ ...region, jpeg: null })).toHaveProperty("jpeg", null);
    expect(browserMacEvents["browser.regionFrame"].safeParse({ ...region, jpeg: "x".repeat(1_400_000) }).success).toBe(false);
    expect(browserMacEvents["browser.regionFrame"].safeParse({ ...region, rect: { ...region.rect, width: -1 } }).success).toBe(false);
  });
  it("leaves the picture stream event every daemon sends as it was", () => {
    expect(Object.keys(browserEvents)).toEqual(["browser.streamFrame"]);
  });
});
