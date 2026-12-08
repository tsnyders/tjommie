import { expect, it } from "vitest";
import { cameraFor, cameraMoves, checkMusic, checkStereo, clearOfSidebar, panFor, pressSamples, findLeaks, layOut, parseBeats, planCuts, soundCues, type Timeline } from "./demo-video.ts";

const timeline: Timeline = {
  viewport: { width: 1600, height: 900 },
  marks: [
    { name: "overview", start_ms: 0, end_ms: 5500 },
    { name: "chat", start_ms: 6000, end_ms: 18000 },
    { name: "exchange", start_ms: 25000, end_ms: 30000 },
    { name: "routines", start_ms: 31000, end_ms: 34500 },
  ],
  clicks: [{ t_ms: 12000, x: 10, y: 20 }, { t_ms: 20000, x: 1, y: 1 }],
  keys: [6600, 22000],
  focus: [],
};
const cuts = planCuts(timeline, 35000);

it("lays the slots out and snaps to beats that are near enough", () => {
  expect(layOut(cuts, [2900, 8200, 18400, 23000, 26100]).map((s) => [s.startMs, s.durationMs])).toEqual([
    [0, 2900], [2900, 5300], [8200, 9800], [18000, 5000], [23000, 3100], [26100, 3900],
  ]);
});
it("leaves a cut where it is rather than speed a segment past its limit", () => {
  const long = { ...timeline, marks: timeline.marks.map((m) => (m.name === "routines" ? { ...m, end_ms: 35750 } : m)) };
  expect(layOut(planCuts(long, 40000), [25750])[4].durationMs).toBe(3000);
});
it("makes sounds only for what is on camera", () => {
  expect(soundCues(timeline, cuts, layOut(cuts, []), 0)).toEqual([
    { atMs: 8500, kind: "key", key: 0 },
    { atMs: 13000, kind: "click" },
  ]);
});
it("keeps the camera inside the app's frame", () => {
  const size = { width: 1600, height: 900 };
  const corner = cameraFor({ x: 0, y: 800, width: 400, height: 100 }, size, size, 1.3);
  expect([corner.scale, corner.x]).toEqual([1.3, 0]);
  expect(corner.y).toBeCloseTo(-270);
  const middle = cameraFor({ x: 600, y: 400, width: 400, height: 100 }, size, size, 1.3);
  expect(middle.x).toBeCloseTo(-240);
  expect(middle.y).toBeCloseTo(-135);
  expect(cameraFor({ x: 0, y: 0, ...size }, size, size, 1.3)).toEqual({ scale: 1, x: 0, y: 0 });
});
it("glides onto the overview's cards, and opens every other scene on the whole app", () => {
  const seen: Timeline = {
    ...timeline,
    focus: [
      { name: "agents", t_ms: 100, x: 600, y: 400, width: 400, height: 100 },
      { name: "approval", t_ms: 12000, x: 600, y: 400, width: 400, height: 100 },
    ],
  };
  const size = { width: 1600, height: 900 };
  const moves = cameraMoves(seen, cuts, layOut(cuts, []), size, size, 90, 0, 1.3);
  expect(moves.map((m) => [m.atMs, m.durationMs])).toEqual([[3000, 0], [3000, 5000], [8000, 0], [13000, 900], [18000, 0], [23000, 0]]);
  // The overview drifts down onto its cards at its final framing (a push from wider would cross the sidebar).
  expect(moves[0]?.pose.scale).toBeCloseTo(1.3);
  expect(moves[0]?.pose.y).toBeCloseTo(-135 + 90);
  expect(moves[1]?.pose.scale).toBeCloseTo(1.3);
  expect(moves[1]?.pose.y).toBeCloseTo(-135);
  expect(moves[2]?.pose).toEqual({ scale: 1, x: 0, y: 0 });
  expect(moves[3]?.pose.scale).toBeCloseTo(1.3);
});
it("never cuts through the sidebar: it leaves the frame, or it all stays in", () => {
  const wide = { width: 1600, height: 900 };
  const composer = { x: 375, y: 761, width: 1175, height: 92 };
  const out = clearOfSidebar(cameraFor(composer, wide, wide, 1.3), composer, wide, wide, 351, 1.3);
  expect(out.scale).toBeCloseTo(1600 / 1249);
  expect(-out.x / out.scale).toBeCloseTo(351);
  const tall = { width: 1040, height: 1000 };
  const field = { x: 330, y: 876, width: 666, height: 82 };
  const kept = clearOfSidebar(cameraFor(field, tall, tall, 1.3), field, tall, tall, 260, 1.3);
  expect([kept.scale, kept.x]).toEqual([1040 / 996, 0]);
  const whole = { scale: 1, x: 0, y: 0 };
  expect(clearOfSidebar(whole, composer, wide, wide, 351, 1.3)).toEqual(whole);
});
it("pans a window smaller than the app onto each focus, at the app's own size", () => {
  const app = { width: 1040, height: 1000 };
  const window = { width: 768, height: 778 };
  const cards = panFor({ x: 334, y: 279, width: 658, height: 466 }, app, app, window);
  expect(cards.scale).toBe(1);
  expect(cards.x).toBe(-272);
  expect(cards.y).toBeCloseTo(389 - 512);
  // Taller than the window: its top shows, not its middle.
  expect(panFor({ x: 521, y: 35, width: 506, height: 952 }, app, app, window).y).toBe(-11);
  const moves = cameraMoves(
    { ...timeline, viewport: app, focus: [{ name: "agents", t_ms: 100, x: 334, y: 279, width: 658, height: 466 }] },
    cuts, layOut(cuts, []), app, window, 48, 0, 1,
  );
  expect(moves[0]?.pose.y).toBeCloseTo((moves[1]?.pose.y ?? 0) + 48);
  expect(moves[1]?.pose).toEqual(cards);
});
it("refuses sound that is not two channels", () => {
  expect(() => checkStereo(1, "audio.m4a")).toThrow(/audio\.m4a.*1 channel/);
  expect(() => checkStereo(6, "out.mp4")).toThrow(/out\.mp4/);
  expect(() => checkStereo(2, "out.mp4")).not.toThrow();
});
it("picks a Holy Panda press per key: SPACE for spaces, never the same switch twice running", () => {
  const request = "Fix the failing test, then push the branch";
  const picks = pressSamples(request);
  expect(picks).toHaveLength(request.length);
  expect(picks[3]).toBe("SPACE");
  const presses = picks.filter((pick) => pick !== "SPACE");
  expect(presses.every((pick) => /^GENERIC_R[0-4]$/.test(pick))).toBe(true);
  expect(presses.some((pick, at) => at > 0 && pick === presses[at - 1])).toBe(false);
  expect(new Set(presses).size).toBe(5);
  expect(pressSamples(request)).toEqual(picks);
});
const tallApp = { width: 1040, height: 1000 };
const tallWindow = { width: 764, height: 778 };
const pan = { titleBar: 32, soft: 20, overview: { top: 150, push: 1.03 } };
const shown = (pose: { scale: number; x: number } | undefined): [number, number] =>
  pose ? [-pose.x / pose.scale, -pose.x / pose.scale + tallWindow.width / pose.scale] : [0, 0];
it("zooms the 9:16 window onto what is typed, then holds the conversation's whole column once it is sent", () => {
  const seen: Timeline = {
    ...timeline,
    viewport: tallApp,
    focus: [
      { name: "composer", t_ms: 6600, x: 300, y: 888, width: 700, height: 74 },
      { name: "approval", t_ms: 12500, x: 300, y: 712, width: 600, height: 131 },
      { name: "reply", t_ms: 16000, x: 300, y: 767, width: 700, height: 96 },
    ],
  };
  const moves = cameraMoves(seen, cuts, layOut(cuts, []), tallApp, tallWindow, 48, 276, 1.6, pan).filter((m) => m.atMs >= 8000 && m.atMs < 18000);
  // The scene's opening, the typing (the first key), and the send (the first click after the last key, at 12000).
  expect(moves.map((m) => m.atMs)).toEqual([8000, 8500, 13000]);
  const [opening, typing, column] = moves.map((m) => m.pose);
  expect(opening?.scale).toBe(1);
  expect(typing?.scale).toBeCloseTo(1.6);
  // Typing: the left of the message box, where the words are, from the content's edge; never the sidebar.
  expect(shown(typing)[0]).toBeGreaterThanOrEqual(276);
  expect(shown(typing)[0]).toBeLessThanOrEqual(300);
  // Sent: the whole column (the bubble at its right, the card at its left), at the app's own size, down to the box.
  expect(column).toEqual({ scale: 1, x: -276, y: -(1000 - 778) });
});
it("pushes the 9:16 overview in slowly, its top edge held where it cuts no line", () => {
  const seen: Timeline = { ...timeline, viewport: tallApp, focus: [{ name: "agents", t_ms: 100, x: 304, y: 398, width: 692, height: 226 }] };
  const [from, to] = cameraMoves(seen, cuts, layOut(cuts, []), tallApp, tallWindow, 48, 276, 1.6, pan);
  expect(from).toEqual({ atMs: 3000, durationMs: 0, pose: { scale: 1, x: -276, y: -150 } });
  expect(to?.atMs).toBe(3000);
  expect(to?.durationMs).toBe(5000);
  expect(to?.pose.scale).toBe(1.03);
  expect(shown(to?.pose)[0]).toBeCloseTo(276);
  expect(-(to?.pose.y ?? 0) / 1.03).toBeCloseTo(150);
});
it("keeps the app's title bar out of the 9:16 window, and the chat beside the exchange panel", () => {
  const seen: Timeline = {
    ...timeline,
    viewport: tallApp,
    focus: [
      { name: "exchange", t_ms: 25500, x: 568, y: 32, width: 460, height: 956 },
      { name: "routines", t_ms: 31500, x: 304, y: 153, width: 692, height: 472 },
    ],
  };
  const moves = cameraMoves(seen, cuts, layOut(cuts, []), tallApp, tallWindow, 48, 276, 1.6, pan).filter((m) => m.atMs >= 18000);
  const [opening, panel, routines] = moves.map((m) => m.pose);
  expect(opening).toEqual({ scale: 1, x: -276, y: -32 });
  const scale = (764 - 32) / 460;
  expect(panel?.scale).toBeCloseTo(scale);
  // The window starts at the panel's own edge, overhanging the app's right edge only inside its soft side edge.
  expect(shown(panel)[0]).toBeCloseTo(568);
  expect(shown(panel)[1]).toBeLessThanOrEqual(1040 + 20 / scale);
  expect(-(panel?.y ?? 0) / scale).toBeCloseTo(32);
  expect(routines).toEqual({ scale: 1, x: -276, y: -32 });
});
it("refuses a track too short for its start", () => {
  expect(() => checkMusic(31000, 2000)).toThrow(/music/i);
  expect(() => checkMusic(101000, 2000)).not.toThrow();
});
it("reads the beat grid hyperframes writes, in ms", () => {
  // The start of C:\TjommieDemo\edit\digital-clouds.beats.json (`hyperframes beats`).
  const sample = `{ "version": 1, "audio": "assets/digital-clouds.mp3", "beats": [
    { "time": 0.165, "strength": 0.877 }, { "time": 0.635, "strength": 0.504 }, { "time": 1.105, "strength": 0.347 } ] }`;
  expect(parseBeats(sample)).toEqual([165, 635, 1105]);
  expect(() => parseBeats(`{ "version": 2, "beats": [] }`)).toThrow(/beat/i);
});
it("fails when the video ends before a mark", () => {
  expect(() => planCuts(timeline, 20000)).toThrow(/exchange/);
});
it("fails when a segment cannot fit", () => {
  const long = { ...timeline, marks: timeline.marks.map((m) => (m.name === "chat" ? { ...m, end_ms: 24000 } : m)) };
  expect(() => planCuts(long, 35000)).toThrow(/chat/);
});
it("finds a name in UTF-8 and UTF-16, whatever its case", () => {
  expect(findLeaks(Buffer.from("xxSomeOnexx"), ["someone"])).toEqual(["someone"]);
  expect(findLeaks(Buffer.from("someone", "utf16le"), ["someone"])).toEqual(["someone"]);
  expect(findLeaks(Buffer.from("clean"), ["someone"])).toEqual([]);
});
it("refuses a scan with nothing to look for", () => {
  expect(() => findLeaks(Buffer.from("x"), [])).toThrow();
  expect(() => findLeaks(Buffer.from("x"), [""])).toThrow();
});
