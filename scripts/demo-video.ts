// The demo video's edit and privacy scan (docs/superpowers/specs/2026-11-27-demo-edit-design.md). A take from
// scripts/demo-video-record.ps1 (raw.mp4 and timeline.json) is cut by its marks, each span fitted to its slot of the
// storyboard (the slots' edges moved onto the music's beats where they can be), with sounds for the keys typed and the
// clicks made on camera, and a camera that follows what each scene is about.
//
//   node scripts/demo-video.ts compose --size wide|tall --take <dir> --music <file> --beats <file> --project <dir> --link <text>
//                                      --keys <Holy Panda dir> [--music-start-ms 2000] [--offset-ms 0]
//   node scripts/demo-video.ts mux --video <rendered mp4> --audio <project>/assets/audio.m4a --out <mp4>
//   node scripts/demo-video.ts scan <files...>
//
// `compose` writes the clips, the sound (assets/audio.m4a) and index.html into a HyperFrames project outside the repository
// (scaffold it once with `hyperframes init`), which `hyperframes render` then renders.
// `scan` searches each file's bytes, in UTF-8 and UTF-16, for this PC's user name, computer name and profile path.

import { execFileSync, spawnSync } from "node:child_process";
import { copyFileSync, existsSync, mkdirSync, readdirSync, readFileSync, writeFileSync } from "node:fs";
import { homedir, hostname, userInfo } from "node:os";
import { join, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { parseArgs } from "node:util";

export type Mark = { name: "overview" | "chat" | "exchange" | "routines"; start_ms: number; end_ms: number };
export type Click = { t_ms: number; x: number; y: number };
export type Rect = { x: number; y: number; width: number; height: number };
export type Focus = Rect & { name: string; t_ms: number };
export type Timeline = {
  viewport: { width: number; height: number };
  marks: Mark[];
  clicks: Click[];
  keys: number[];
  focus: Focus[];
};
export type Cut = { name: Mark["name"]; startMs: number; endMs: number; slotMs: number; speed: number };
export type Slot = { name: "opening" | Mark["name"] | "end"; startMs: number; durationMs: number };
/** A sound to play; a key carries its index in the typed request (which says whether it is a space). */
export type Sound = { atMs: number; kind: "key" | "click"; key?: number };

const ORDER: Mark["name"][] = ["overview", "chat", "exchange", "routines"];
const SLOT_MS: Record<Mark["name"], number> = { overview: 5000, chat: 10000, exchange: 5000, routines: 3000 };
export const OPENING_MS = 3000;
export const END_MS = 4000;
export const TOTAL_MS = 30000;
const SLOWEST = 0.8;
const FASTEST = 1.6;
/** How far a slot's edge may move to land on a beat. */
const SNAP_MS = 250;

/** Each mark, in storyboard order, fitted to its slot: a span may play from 0.8 to 1.6 times as fast, and no faster or slower. */
export function planCuts(timeline: Timeline, rawDurationMs: number): Cut[] {
  return ORDER.map((name) => {
    const found = timeline.marks.filter((mark) => mark.name === name);
    const [mark] = found;
    if (!mark || found.length !== 1) throw new Error(`The timeline has ${found.length} ${name} marks; it needs one.`);
    if (mark.end_ms > rawDurationMs) {
      throw new Error(
        `The ${name} mark ends at ${mark.end_ms} ms, after the video ends at ${rawDurationMs} ms: the capture stalled or the window was minimised.`,
      );
    }
    const slotMs = SLOT_MS[name];
    const spanMs = mark.end_ms - mark.start_ms;
    const speed = spanMs / slotMs;
    if (!(speed >= SLOWEST && speed <= FASTEST)) {
      throw new Error(`The ${name} mark lasts ${spanMs} ms, which does not fit its ${slotMs} ms slot at 0.8 to 1.6 times its speed.`);
    }
    return { name, startMs: mark.start_ms, endMs: mark.end_ms, slotMs, speed };
  });
}

/**
 * The 30 s: the opening headline, the cuts, the end card. Each edge between two slots moves to the nearest beat within
 * 250 ms, unless that would play a cut on either side of it outside 0.8 to 1.6 times its speed; then it stays.
 */
export function layOut(cuts: Cut[], beatsMs: number[]): Slot[] {
  const names: Slot["name"][] = ["opening", ...cuts.map((cut) => cut.name), "end"];
  const lengths = [OPENING_MS, ...cuts.map((cut) => cut.slotMs), END_MS];
  const edges = [0];
  for (const length of lengths) edges.push((edges.at(-1) ?? 0) + length);
  if (edges.at(-1) !== TOTAL_MS) throw new Error(`The slots last ${edges.at(-1)} ms, not ${TOTAL_MS}.`);
  // The span a slot plays, when it is a cut: its speed is span / duration.
  const spanOf = (slot: number): number | undefined => {
    const cut = cuts[slot - 1];
    return slot >= 1 && slot <= cuts.length && cut ? cut.endMs - cut.startMs : undefined;
  };
  const fits = (slot: number, from: number, to: number): boolean => {
    const span = spanOf(slot);
    return span === undefined || (to > from && span / (to - from) >= SLOWEST && span / (to - from) <= FASTEST);
  };
  for (let edge = 1; edge < edges.length - 1; edge++) {
    const at = edges[edge] ?? 0;
    const beat = beatsMs.reduce<number | undefined>(
      (best, candidate) =>
        Math.abs(candidate - at) <= SNAP_MS && (best === undefined || Math.abs(candidate - at) < Math.abs(best - at)) ? candidate : best,
      undefined,
    );
    if (beat === undefined) continue;
    const before = edges[edge - 1] ?? 0;
    const after = edges[edge + 1] ?? TOTAL_MS;
    if (fits(edge - 1, before, beat) && fits(edge, beat, after)) edges[edge] = beat;
  }
  return names.map((name, slot) => {
    const startMs = edges[slot] ?? 0;
    return { name, startMs, durationMs: (edges[slot + 1] ?? TOTAL_MS) - startMs };
  });
}

/** Where `t` (take time, ms) plays in the video, or undefined when it is in none of the cuts. */
export function videoTime(t: number, cuts: Cut[], slots: Slot[]): number | undefined {
  for (const cut of cuts) {
    if (t < cut.startMs || t >= cut.endMs) continue;
    const slot = slots.find((candidate) => candidate.name === cut.name);
    if (!slot) return undefined;
    return slot.startMs + ((t - cut.startMs) * slot.durationMs) / (cut.endMs - cut.startMs);
  }
  return undefined;
}

/** What the take types into the message box (demo_video.rs): its keys' sounds are chosen from it. Keep the two the same. */
export const REQUEST = "Fix the failing test, then push the branch";
const KEY_LEVEL = 2.4;
/** How far the music dips under the typing: 0.65 is -9 dB. */
const DUCK = 0.65;
const RELEASE_MS = 40;
const RELEASE_LEVEL = 0.6;
const CLICK_LEVEL = 0.8;

/**
 * The Holy Panda press for each character typed: SPACE for a space, else one of GENERIC_R0 to R4, spread by a fixed pattern
 * (every render the same) that never plays the same one twice running.
 */
export function pressSamples(text: string): string[] {
  let last = -1;
  return [...text].map((char, at) => {
    if (char === " ") return "SPACE";
    let pick = (at * 3) % 5;
    if (pick === last) pick = (pick + 1) % 5;
    last = pick;
    return `GENERIC_R${pick}`;
  });
}

/** A sound for each key typed and each click made on camera (inside a cut), at its time in the video, in order. */
export function soundCues(timeline: Timeline, cuts: Cut[], slots: Slot[], offsetMs: number): Sound[] {
  const sounds: Sound[] = [];
  timeline.keys.forEach((t, key) => {
    const atMs = videoTime(t + offsetMs, cuts, slots);
    if (atMs !== undefined) sounds.push({ atMs, kind: "key", key });
  });
  for (const click of timeline.clicks) {
    const atMs = videoTime(click.t_ms + offsetMs, cuts, slots);
    if (atMs !== undefined) sounds.push({ atMs, kind: "click" });
  }
  return sounds.sort((a, b) => a.atMs - b.atMs);
}

/**
 * The camera on `focus` (viewport units) for the app's frame (`frame` pixels): a top-left-origin scale and offset. The scale
 * fills at most 80% of the frame with the focus, never below 1 nor above `maxScale`; the focus's centre goes to the frame's
 * centre, as far as the scaled frame still covers the whole frame (no empty background inside the app's frame).
 */
export function cameraFor(
  focus: Rect,
  viewport: { width: number; height: number },
  frame: { width: number; height: number },
  maxScale: number,
): { scale: number; x: number; y: number } {
  const across = frame.width / viewport.width;
  const down = frame.height / viewport.height;
  const width = focus.width * across;
  const height = focus.height * down;
  const fill = 0.8 * Math.min(frame.width / width, frame.height / height);
  const scale = Math.min(maxScale, Math.max(1, fill));
  const centreX = (focus.x + focus.width / 2) * across;
  const centreY = (focus.y + focus.height / 2) * down;
  const clamp = (value: number, size: number): number => Math.min(0, Math.max(size * (1 - scale), value)) + 0;
  return {
    scale,
    x: clamp(frame.width / 2 - scale * centreX, frame.width),
    y: clamp(frame.height / 2 - scale * centreY, frame.height),
  };
}

/** The beats, in ms of the track, from the file `hyperframes beats` writes (`{ version: 1, beats: [{ time, strength }] }`). */
export function parseBeats(json: string): number[] {
  const data = JSON.parse(json) as { version?: unknown; beats?: unknown };
  if (data.version !== 1 || !Array.isArray(data.beats)) throw new Error("Not a version 1 beat grid from `hyperframes beats`.");
  return data.beats.map((beat: { time?: unknown }) => {
    if (typeof beat.time !== "number") throw new Error("A beat without a time.");
    return Math.round(beat.time * 1000);
  });
}

/** Refuses sound of other than two channels: the music is stereo, and so is everything made from it. */
export function checkStereo(channels: number, file: string): void {
  if (channels !== 2) throw new Error(`${file} has ${channels} channel${channels === 1 ? "" : "s"} of sound; it must have 2 (stereo).`);
}

/** `checkStereo` on the first audio stream of `file`. */
function requireStereo(file: string): void {
  checkStereo(Number(ffprobe(file, "stream=channels").channels ?? 0), file);
}

/** Refuses a track that ends before its 30 s from `startMs` do. */
export function checkMusic(durationMs: number, startMs: number): void {
  if (durationMs < startMs + TOTAL_MS) {
    throw new Error(`The music lasts ${durationMs} ms: starting at ${startMs} ms it ends before the video's ${TOTAL_MS} ms.`);
  }
}

/** Which `needles` are in `bytes`, ignoring case, as UTF-8 (or any single-byte text) or UTF-16 at either byte alignment. */
export function findLeaks(bytes: Uint8Array, needles: string[]): string[] {
  if (needles.length === 0 || needles.some((needle) => needle.trim() === "")) {
    throw new Error("Nothing to search for: a scan needs non-empty strings.");
  }
  const buffer = Buffer.from(bytes.buffer, bytes.byteOffset, bytes.byteLength);
  const forms = needles.map((needle) => [needle.toLowerCase(), Buffer.from(needle, "utf8").toString("latin1").toLowerCase()]);
  // In pieces, so a file of any size fits in a string; each piece overlaps the next by more than any needle.
  const piece = 64 * 1024 * 1024;
  const overlap = 4 * Math.max(...needles.map((needle) => Buffer.byteLength(needle))) + 4;
  const found = new Set<number>();
  for (let start = 0; start < buffer.length; start += piece) {
    const part = buffer.subarray(start, Math.min(buffer.length, start + piece + overlap));
    const texts = [part.toString("latin1"), part.toString("utf16le"), part.subarray(1).toString("utf16le")].map((text) =>
      text.toLowerCase(),
    );
    forms.forEach((ways, at) => {
      if (texts.some((text) => ways.some((way) => text.includes(way)))) found.add(at);
    });
  }
  return needles.filter((_, at) => found.has(at));
}

// ---------------------------------------------------------------------------------------------------------------------
// The composition

type Pose = { scale: number; x: number; y: number };
/** A camera move at `atMs` of the video, over `durationMs` (0: a cut straight to the pose). */
export type Move = { atMs: number; durationMs: number; pose: Pose };

const MOVE_MS = 900;
/** Room (px of the window) kept around a focus the camera zooms onto. */
const MARGIN = 16;
/** A zoom smaller than this is not worth the cut it costs at the window's edges: the window stays at the app's size. */
const WORTH = 1.15;

/** A panning (9:16) window's own rules, in the take's px at its zoom. ponytail: measured in the 1040x1000 take at 100%;
 * measure again if the take's size, zoom or the app's layout changes. */
export type Pan = {
  /** The app's title bar: the window never shows its buttons. */
  titleBar: number;
  /** The window's soft side edges (px of the window): it may overhang the app by as much, unseen. */
  soft: number;
  /** The overview: its top edge, in the only gap there tall enough for the window's top fade (above "Needs you"), and
   * how far it pushes in through its slot (no further: its cards' edges would reach the soft side edges). */
  overview: { top: number; push: number };
};

/** When the request is sent (take ms): the first click after the last key typed in `cut`, if any. */
export function sentAt(timeline: Timeline, cut: Cut): number | undefined {
  const keys = timeline.keys.filter((t) => t >= cut.startMs && t < cut.endMs);
  if (keys.length === 0) return undefined;
  const last = Math.max(...keys);
  return timeline.clicks.find((click) => click.t_ms > last && click.t_ms < cut.endMs)?.t_ms;
}

/**
 * The camera through the video. The overview drifts for its whole slot (`drift` px, down) onto its cards, or, panning with
 * `pan`, pushes in slowly; each other scene opens on the whole app (zooming; panning, on its first focus), so its first
 * click shows, then moves (0.9 s) to each of its focuses as it comes on screen.
 */
export function cameraMoves(
  timeline: Timeline,
  cuts: Cut[],
  slots: Slot[],
  app: { width: number; height: number },
  window: { width: number; height: number },
  drift: number,
  left: number,
  most: number,
  pan?: Pan,
): Move[] {
  const moves: Move[] = [];
  // A window smaller than the app pans over it (zooming where the focus allows); a window the app's size zooms in on it.
  const pans = window.width < app.width || window.height < app.height;
  const across = app.width / timeline.viewport.width;
  const edge = left * across;
  const aim = (focus: Focus | Rect, limit: number): Pose => {
    if (!pans) return clearOfSidebar(cameraFor(focus, timeline.viewport, app, limit), focus, timeline.viewport, app, left, most);
    const name = "name" in focus ? focus.name : "";
    // The message box holds its words at its left and its buttons at its right, with nothing between: the window zooms
    // onto the left part, so its edge falls in that gap and cuts through neither.
    const part = name === "composer" ? { ...focus, width: Math.min(focus.width, (window.width - 2 * MARGIN) / limit / across) } : focus;
    const pose = panFor(part, timeline.viewport, app, window, limit, edge, pan?.titleBar ?? 0);
    // The exchange is a panel over the chat at the app's right edge: zoomed onto it, the window starts at the panel's
    // edge (the chat beside it would show in slivers), overhanging the app's right edge inside the soft side edge.
    if (pan && name === "exchange" && pose.scale > 1) {
      const from = focus.x * across;
      if (from + window.width / pose.scale - app.width <= pan.soft / pose.scale) return { ...pose, x: -from * pose.scale };
    }
    return pose;
  };
  for (const cut of cuts) {
    const slot = slots.find((candidate) => candidate.name === cut.name);
    if (!slot) continue;
    const end = slot.startMs + slot.durationMs;
    const focuses = timeline.focus
      .filter((focus) => focus.t_ms >= cut.startMs && focus.t_ms < cut.endMs)
      .sort((a, b) => a.t_ms - b.t_ms);
    const [first] = focuses;
    if (cut.name === "overview" && first && pans && pan) {
      // Every other top edge on the Agents page cuts a line (the title, the filters): it holds, and the window pushes in
      // from the content's edge.
      const at = (scale: number): Pose => ({ scale, x: -edge * scale + 0, y: -pan.overview.top * scale + 0 });
      moves.push({ atMs: slot.startMs, durationMs: 0, pose: at(1) });
      moves.push({ atMs: slot.startMs, durationMs: slot.durationMs, pose: at(pan.overview.push) });
      continue;
    }
    if (cut.name === "overview" && first) {
      const target = aim(first, most);
      // From a little higher, drifting down onto the cards at their own framing (a push from wider would cross the sidebar).
      const from = { ...target, y: Math.min(0, target.y + drift) };
      moves.push({ atMs: slot.startMs, durationMs: 0, pose: from });
      moves.push({ atMs: slot.startMs, durationMs: slot.durationMs, pose: target });
      continue;
    }
    // Zooming, the scene opens on the whole app; panning, on its first focus at the app's own size.
    moves.push({ atMs: slot.startMs, durationMs: 0, pose: pans && first ? aim(first, 1) : { scale: 1, x: 0, y: 0 } });
    // Panning, once the request is sent the window holds the conversation's whole column at the app's size: the bubble
    // reaches the column's right edge and the agent's lines and card its left, so any closer framing cuts one of them.
    const sent = pans ? sentAt(timeline, cut) : undefined;
    const column = focuses.find((focus) => focus.name === "composer");
    for (const focus of focuses) {
      // Panning, the result appears inside the card's framing, which holds (a wider reply framing would zoom back out).
      if (pans && (focus.name === "reply" || (sent !== undefined && column && focus.t_ms > sent))) continue;
      const atMs = videoTime(focus.t_ms, cuts, slots) ?? slot.startMs;
      moves.push({ atMs, durationMs: Math.min(MOVE_MS, end - atMs), pose: aim(focus, most) });
    }
    if (sent !== undefined && column) {
      const atMs = videoTime(sent, cuts, slots) ?? slot.startMs;
      moves.push({ atMs, durationMs: Math.min(MOVE_MS, end - atMs), pose: aim(column, 1) });
    }
  }
  return moves;
}

/**
 * The camera for a window smaller than the app (the 9:16 cut): the app at its own size (sharp), or zoomed up to
 * `maxScale` when the focus then still fits across the window (with a margin) and the zoom is worth it, moved so that the
 * focus sits in the middle of the window, or, if it is taller or wider than the window shows, so that its top or left edge
 * shows (24 px in). The window never shows left of `left` (px, the content's edge: no sidebar) nor above `top` (px, the
 * app's title bar), and the app always covers it.
 */
export function panFor(
  focus: Rect,
  viewport: { width: number; height: number },
  app: { width: number; height: number },
  window: { width: number; height: number },
  maxScale = 1,
  left = 0,
  top = 0,
): Pose {
  const across = app.width / viewport.width;
  const down = app.height / viewport.height;
  const fit = Math.min(maxScale, (window.width - 2 * MARGIN) / (focus.width * across));
  const scale = fit >= WORTH ? fit : 1;
  const place = (start: number, length: number, shown: number, whole: number, from: number): number => {
    const seen = shown / scale;
    const wanted = length > seen ? start - 24 / scale : start + length / 2 - seen / 2;
    const view = Math.max(Math.min(from, whole - seen), Math.min(whole - seen, wanted));
    return -Math.max(0, view) * scale + 0;
  };
  return {
    scale,
    x: place(focus.x * across, focus.width * across, window.width, app.width, left),
    y: place(focus.y * down, focus.height * down, window.height, app.height, top),
  };
}

/**
 * `pose` moved so that its frame never cuts through the sidebar (half-words at the edge). The frame's left edge goes to
 * the content's left edge `left` (viewport units) with the sidebar wholly out, when a scale within `maxScale` allows it and
 * the focus still fits; else to the app's own left edge with the sidebar wholly in, at a scale that still holds the focus.
 */
export function clearOfSidebar(
  pose: Pose,
  focus: Rect,
  viewport: { width: number; height: number },
  frame: { width: number; height: number },
  left: number,
  maxScale: number,
): Pose {
  const across = frame.width / viewport.width;
  const down = frame.height / viewport.height;
  const edge = left * across;
  const cut = -pose.x / pose.scale;
  if (cut <= 0.5 || cut >= edge - 0.5) return pose;
  const centreX = (focus.x + focus.width / 2) * across;
  const right = (focus.x + focus.width) * across;
  const centreY = (focus.y + focus.height / 2) * down;
  const vertical = (scale: number): number =>
    Math.min(0, Math.max(frame.height * (1 - scale), frame.height / 2 - scale * centreY)) + 0;
  const out = Math.max(pose.scale, frame.width / (frame.width - edge));
  if (out <= maxScale && right <= edge + frame.width / out) {
    const shown = frame.width / out;
    const from = Math.min(frame.width - shown, Math.max(edge, centreX - shown / 2));
    return { scale: out, x: -from * out + 0, y: vertical(out) };
  }
  const scale = Math.max(1, Math.min(pose.scale, frame.width / right));
  return { scale, x: 0, y: vertical(scale) };
}

type Size = "wide" | "tall";
type Box = { x: number; y: number; width: number; height: number };
/** Text set at its centre (`x`, `y`) on lines of at most `chars` characters. */
type Text = { x: number; y: number; size: number; chars: number };
type Layout = {
  canvas: { width: number; height: number };
  /** Where the app shows, for a take of size `app` whose content starts at `content` (px). */
  window: (app: { width: number; height: number }, content: number) => Box;
  /** Soft top and bottom edges (px), for a window that cuts across the app. */
  fade: number;
  /** A different top edge, if set (px). */
  fadeTop?: number;
  /** Soft left and right edges (px): a zoomed 9:16 window crosses the right-aligned bubbles. */
  fadeSide: number;
  /** The camera's largest zoom. */
  zoom: number;
  headline: Text;
  opening: Text;
  end: { x: number; y: number; title: number; line: number; link: number };
  /** How far (px) the overview drifts down onto its cards. */
  drift: number;
  /** A panning window's own rules (its soft side edges are `fadeSide`). */
  pan?: Omit<Pan, "soft">;
  /** The empty chat's "Forge is ready" block (take px): zoomed onto the message box, the window's top edge crosses its
   * line, so it fades out under the panel's own colour as the camera goes in, and the patch goes once the request is sent
   * (the app has cleared the block by then, and the conversation has not reached its place yet). */
  lid?: Rect;
};

// The 9:16 cut keeps its text and its window into the app inside the area that TikTok, Reels and Shorts leave clear of
// their own buttons and captions (HyperFrames' social safe areas: from y 288 to 1248, and x 120 to 888 above y 840, 780
// below): centred on x 504, not on the canvas. The app is wider than that area, so the camera pans across it at its own
// size instead of showing all of it under the platforms' buttons.
const LAYOUT: Record<Size, Layout> = {
  wide: {
    canvas: { width: 1920, height: 1080 },
    window: (app) => ({ x: Math.round((1920 - app.width) / 2), y: 30, width: app.width, height: app.height }),
    // Zoomed in, the frame's top and bottom edges cross lines of text: they fade out rather than cut.
    fade: 24,
    fadeSide: 0,
    zoom: 1.3,
    headline: { x: 960, y: 1005, size: 54, chars: 60 },
    opening: { x: 960, y: 540, size: 118, chars: 60 },
    end: { x: 960, y: 540, title: 176, line: 50, link: 40 },
    drift: 90,
  },
  tall: {
    canvas: { width: 1080, height: 1920 },
    // As wide as the app's content (no sidebar at its left edge), at most the safe area's 768.
    window: (app, content) => {
      const width = Math.min(768, Math.round(app.width - content));
      return { x: Math.round(504 - width / 2), y: 470, width, height: 778 };
    },
    fade: 36,
    // The window's top edge rests in narrow gaps (above the Agents page's "Needs you", above the exchange panel's title):
    // a shorter fade there, so the line below it shows whole.
    fadeTop: 24,
    fadeSide: 20,
    // Owner, 2026-11-27: up to about 1.6 on the message box and the card, for a phone; less where more would cut them.
    zoom: 1.6,
    headline: { x: 504, y: 370, size: 60, chars: 18 },
    opening: { x: 504, y: 560, size: 104, chars: 9 },
    end: { x: 504, y: 560, title: 128, line: 38, link: 31 },
    drift: 48,
    pan: { titleBar: 32, overview: { top: 150, push: 1.03 } },
    lid: { x: 480, y: 396, width: 340, height: 170 },
  },
};

const BACKGROUND = "#141412";
const INK = "#EEEEEB";
/** The chat panel's background: Y 40, U 127, V 128 across the take's panel, which is 28, 28, 26 in BT.709 (ffmpeg's
 * default RGB readout rounds it to 27, 27, 24). A patch of exactly this colour renders to the same YUV as the video
 * (checked on a HyperFrames swatch render); 27, 27, 24 rendered a chroma step off, a faint rectangle. */
const PANEL = "#1C1C1A";
const COPY = {
  opening: "Your PC keeps working",
  overview: "A team of AI agents on your PC",
  chat: "You decide what they may do",
  exchange: "They hand work to each other",
  routines: "Work that runs on a schedule",
  title: "Tjommie",
  free: "Free and open source for Windows 11",
  account: "Uses your own Claude or Codex account",
} as const;

/** A line of text broken into lines of at most `most` characters, at spaces. */
function lines(text: string, most: number): string[] {
  const out: string[] = [];
  for (const word of text.split(" ")) {
    const last = out.at(-1);
    if (last !== undefined && `${last} ${word}`.length <= most) out[out.length - 1] = `${last} ${word}`;
    else out.push(word);
  }
  return out;
}

const escapeHtml = (text: string): string =>
  text.replaceAll("&", "&amp;").replaceAll("<", "&lt;").replaceAll(">", "&gt;").replaceAll('"', "&quot;");

/** A headline's markup: each word its own span, so the words can arrive one at a time. */
function words(id: string, text: string, most: number, className: string, start: number, duration: number): string {
  const set = lines(text, most)
    .map((line) => `<span class="line">${line.split(" ").map((word) => `<span class="w">${escapeHtml(word)}</span>`).join(" ")}</span>`)
    .join("");
  return `<div id="${id}" class="${className} clip" data-start="${start}" data-duration="${duration}" data-track-index="3">${set}</div>`;
}

const seconds = (ms: number): number => Math.round(ms) / 1000;

function ffprobe(file: string, entries: string): Record<string, string> {
  const out = execFileSync("ffprobe", ["-v", "error", "-show_entries", entries, "-of", "default=noprint_wrappers=1", file], {
    encoding: "utf8",
  });
  return Object.fromEntries(out.trim().split(/\r?\n/).map((line) => line.split("=") as [string, string]));
}

function ffmpeg(args: string[]): string {
  return execFileSync("ffmpeg", ["-y", "-hide_banner", "-loglevel", "info", "-nostats", ...args], {
    encoding: "utf8",
    stdio: ["ignore", "pipe", "pipe"],
    maxBuffer: 64 * 1024 * 1024,
  });
}

/** ffmpeg, returning what it wrote to stderr (where `loudnorm` prints its measurement). */
function ffmpegStderr(args: string[]): string {
  const result = spawnSync("ffmpeg", ["-hide_banner", "-nostats", ...args], { encoding: "utf8", maxBuffer: 64 * 1024 * 1024 });
  if (result.status !== 0) throw new Error(`ffmpeg failed: ${result.stderr.slice(-2000)}`);
  return result.stderr;
}

type ComposeOptions = {
  size: Size;
  take: string;
  music: string;
  beats: string;
  project: string;
  link: string;
  /** The Holy Panda samples (press/, release/): a copy, outside the downloaded folder. */
  keys: string;
  musicStartMs: number;
  offsetMs: number;
};

/** The music from `musicStartMs` for 30 s with its fades, lowered under the typing, the sounds on their cues, at -14 LUFS. */
function mixAudio(options: ComposeOptions, sounds: Sound[], out: string): void {
  const sfx = join(homedir(), ".agents", "skills", "media-use", "audio", "assets", "sfx");
  const keys = sounds.filter((sound) => sound.kind === "key");
  const clicks = sounds.filter((sound) => sound.kind === "click");
  const total = seconds(TOTAL_MS);
  const graph: string[] = [];
  // The music, 9 dB lower from just before the first key to just after the last (0.2 s ramps), so the keys are heard
  // clearly without being pushed into the limiter (which would dull their thock).
  let duck = "1";
  const [firstKey] = keys;
  const lastKey = keys.at(-1);
  if (firstKey && lastKey) {
    const from = seconds(firstKey.atMs - 250);
    const to = seconds(lastKey.atMs + 350);
    duck = `1-${DUCK}*clip((t-${from})/0.2\\,0\\,1)*clip((${to}-t)/0.2\\,0\\,1)`;
  }
  graph.push(
    `[0:a]aformat=channel_layouts=stereo,atrim=0:${total},asetpts=PTS-STARTPTS,volume=eval=frame:volume='${duck}'[music]`,
  );
  // Each sound: its file, when, how loud. Typing is a Holy Panda switch (tplai/kbsim, MIT): a press per key (SPACE for a
  // space), its release 40 ms later and quieter; clicks are the media-use click.
  type Placement = { file: string; atMs: number; level: number };
  const placements: Placement[] = [];
  const panda = resolve(options.keys);
  const picks = pressSamples(REQUEST);
  for (const key of keys) {
    const index = key.key ?? 0;
    const space = REQUEST[index] === " ";
    // A little variation in level, as typing has (a fixed pattern, so every render is the same).
    const level = KEY_LEVEL * (0.9 + 0.05 * ((index * 3) % 5));
    placements.push({ file: join(panda, "press", `${picks[index] ?? "GENERIC_R0"}.mp3`), atMs: key.atMs, level });
    placements.push({
      file: join(panda, "release", space ? "SPACE.mp3" : "GENERIC.mp3"),
      atMs: key.atMs + RELEASE_MS,
      level: level * RELEASE_LEVEL,
    });
  }
  for (const click of clicks) placements.push({ file: join(sfx, "click.mp3"), atMs: click.atMs, level: CLICK_LEVEL });
  const files = [...new Set(placements.map((placement) => placement.file))];
  const inputs = ["[music]"];
  files.forEach((file, source) => {
    const cues = placements.filter((placement) => placement.file === file);
    // Each file folded to mono, then the same in both channels (centred); its leading silence trimmed (the click starts
    // 45 ms in), or the sound lands late.
    graph.push(
      `[${source + 1}:a]aformat=channel_layouts=mono,aformat=channel_layouts=stereo,silenceremove=start_periods=1:start_threshold=-40dB,atrim=0:0.4,asplit=${cues.length}${cues.map((_, at) => `[s${source}x${at}]`).join("")}`,
    );
    cues.forEach((cue, at) => {
      const ms = Math.round(cue.atMs);
      graph.push(`[s${source}x${at}]adelay=${ms}|${ms},volume=${cue.level.toFixed(2)}[p${source}x${at}]`);
      inputs.push(`[p${source}x${at}]`);
    });
  });
  // Stereo throughout: a mono input once made the whole mix mono.
  graph.push(`${inputs.join("")}amix=inputs=${inputs.length}:normalize=0:duration=first,aformat=channel_layouts=stereo[mix]`);
  const work = join(options.project, ".mix");
  mkdirSync(work, { recursive: true });
  const script = join(work, "mix.txt");
  const sources = [
    "-ss",
    seconds(options.musicStartMs).toString(),
    "-t",
    total.toString(),
    "-i",
    resolve(options.music),
    ...files.flatMap((file) => ["-i", file]),
  ];
  // To -14 LUFS with a true peak at or below -1.5 dB. The music's peaks stand too far above its loudness for a plain gain
  // (or loudnorm's linear mode) to reach -14 under that peak: measure; raise it to -14 and cap the peaks with a limiter
  // (about -3 dB, room for the AAC encode).
  const loudness = (chain: string): number => {
    writeFileSync(script, `${graph.join(";" + NL)};${NL}[mix]${chain}loudnorm=print_format=json[out]`);
    const said = ffmpegStderr([...sources, "-/filter_complex", script, "-map", "[out]", "-f", "null", "-"]);
    const measured = JSON.parse(said.slice(said.lastIndexOf("{"), said.lastIndexOf("}") + 1)) as Record<string, string>;
    const value = Number(measured.input_i);
    if (!Number.isFinite(value)) throw new Error("loudnorm printed no measurement.");
    return value;
  };
  // The gain goes before the limiter, which then holds the peaks (at four times the sample rate, so it sees the true peaks); the limiter takes a little loudness off, so the gain is
  // corrected four times on measurement.
  // The fades come after the limiter, so it does not flatten them.
  const fades = `afade=t=in:st=0:d=0.3,afade=t=out:st=${total - 2}:d=2,`;
  const shaped = (gain: number): string =>
    `volume=${gain.toFixed(2)}dB,aresample=192000,alimiter=limit=0.7:level=false:attack=5:release=60,aresample=48000,${fades}`;
  let gain = -14 - loudness("");
  for (let pass = 0; pass < 4; pass++) gain += -14 - loudness(shaped(gain));
  writeFileSync(script, `${graph.join(";" + NL)};${NL}[mix]${shaped(gain)}aformat=channel_layouts=stereo,atrim=0:${total}[out]`);
  // 320k: at 192k ffmpeg's AAC encoder overshot this limited stereo master by up to 3.5 dB of true peak (-3.1 dB in, -0.5 and
  // +0.4 dB out); at 320k it stays near -2.6.
  ffmpeg([...sources, "-/filter_complex", script, "-map", "[out]", "-ac", "2", "-c:a", "aac", "-b:a", "320k", "-map_metadata", "-1", out]);
  requireStereo(out);
}

/**
 * The rendered video with the composed sound put back exactly as mixed: HyperFrames runs its own pass over the audio
 * (it moved the loudness by up to 0.6 LU). Both streams are copied, not re-encoded; tags are dropped.
 */
function mux(video: string, audio: string, out: string): void {
  ffmpeg([
    "-i",
    resolve(video),
    "-i",
    resolve(audio),
    "-map",
    "0:v:0",
    "-map",
    "1:a:0",
    "-c",
    "copy",
    "-shortest",
    "-map_metadata",
    "-1",
    "-fflags",
    "+bitexact",
    "-movflags",
    "+faststart",
    resolve(out),
  ]);
  requireStereo(out);
}

/** One clip per cut, retimed to its slot, at the take's own size. */
function cutClips(raw: string, cuts: Cut[], slots: Slot[], assets: string): void {
  for (const cut of cuts) {
    const slot = slots.find((candidate) => candidate.name === cut.name);
    if (!slot) continue;
    const factor = (slot.durationMs / (cut.endMs - cut.startMs)).toFixed(6);
    ffmpeg([
      "-ss",
      seconds(cut.startMs).toString(),
      "-t",
      seconds(cut.endMs - cut.startMs).toString(),
      "-i",
      raw,
      "-an",
      "-vf",
      `setpts=(PTS-STARTPTS)*${factor},fps=30,tpad=stop_mode=clone:stop_duration=1,trim=duration=${seconds(slot.durationMs)},setpts=PTS-STARTPTS`,
      "-c:v",
      "libx264",
      "-preset",
      "medium",
      "-crf",
      "14",
      "-pix_fmt",
      "yuv420p",
      "-r",
      "30",
      "-movflags",
      "+faststart",
      "-map_metadata",
      "-1",
      "-fflags",
      "+bitexact",
      join(assets, `cut-${cut.name}.mp4`),
    ]);
  }
}

/** Writes the clips, the sound and `index.html` into the HyperFrames project `options.project` (scaffolded once). */
function compose(options: ComposeOptions): void {
  const project = resolve(options.project);
  if (!existsSync(join(project, "hyperframes.json"))) {
    throw new Error(
      `${project} is not a HyperFrames project. Scaffold it once: hyperframes init <name> --example blank --non-interactive --resolution ${options.size === "wide" ? "landscape" : "portrait"}`,
    );
  }
  const layout = LAYOUT[options.size];
  const raw = resolve(options.take, "raw.mp4");
  const timeline = JSON.parse(readFileSync(resolve(options.take, "timeline.json"), "utf8")) as Timeline;
  if (timeline.keys.length !== REQUEST.length) {
    throw new Error(`The take typed ${timeline.keys.length} keys, but REQUEST has ${REQUEST.length} characters: keep it the same as demo_video.rs.`);
  }
  const video = ffprobe(raw, "stream=width,height:format=duration");
  const frame = { width: Number(video.width), height: Number(video.height) };
  const cuts = planCuts(timeline, Math.round(Number(video.duration) * 1000));
  checkMusic(Math.round(Number(ffprobe(resolve(options.music), "format=duration").duration) * 1000), options.musicStartMs);
  // The beats, moved from the track's time to the video's: the music starts `musicStartMs` into the track.
  const beats = parseBeats(readFileSync(resolve(options.beats), "utf8"))
    .map((beat) => beat - options.musicStartMs)
    .filter((beat) => beat > 0 && beat < TOTAL_MS);
  const slots = layOut(cuts, beats);
  const sounds = soundCues(timeline, cuts, slots, options.offsetMs);
  // The content's left edge: just inside the content panel, left of everything the camera follows there (the exchange is
  // a panel on the right). ponytail: read from the focuses, not the layout; log the panel's edge in the take if this drifts.
  const content = timeline.focus.filter((focus) => focus.name !== "exchange").map((focus) => focus.x);
  const contentLeft = content.length > 0 ? Math.min(...content) - 24 : 0;
  const box = layout.window(frame, (contentLeft * frame.width) / timeline.viewport.width);
  const pan = layout.pan && { ...layout.pan, soft: layout.fadeSide };
  const moves = cameraMoves(timeline, cuts, slots, frame, box, layout.drift, contentLeft, layout.zoom, pan);
  // The empty chat's patch: in with the move onto the message box, gone when the move back out after the send ends.
  const chat = cuts.find((cut) => cut.name === "chat");
  const typed = timeline.focus.find((focus) => focus.name === "composer");
  const sent = chat && sentAt(timeline, chat);
  const typingAt = typed && videoTime(typed.t_ms, cuts, slots);
  const sentVideo = sent === undefined ? undefined : videoTime(sent, cuts, slots);
  const lid =
    layout.lid && typingAt !== undefined && sentVideo !== undefined
      ? { rect: layout.lid, start: seconds(typingAt), end: seconds(sentVideo + MOVE_MS) }
      : undefined;
  const rings = timeline.clicks.flatMap((click) => {
    const atMs = videoTime(click.t_ms + options.offsetMs, cuts, slots);
    const x = (click.x * frame.width) / timeline.viewport.width;
    const y = (click.y * frame.height) / timeline.viewport.height;
    return atMs === undefined ? [] : [{ atMs, x, y }];
  });

  const assets = join(project, "assets");
  mkdirSync(join(assets, "fonts"), { recursive: true });
  const fonts = fileURLToPath(new URL("../tjommie-rs/design/fonts/", import.meta.url));
  for (const font of readdirSync(fonts).filter((name) => name.endsWith(".ttf"))) copyFileSync(join(fonts, font), join(assets, "fonts", font));
  cutClips(raw, cuts, slots, assets);
  mixAudio(options, sounds, join(assets, "audio.m4a"));

  const { width, height } = layout.canvas;
  // A text block centred on `x`: as wide as the canvas allows around it.
  const across = (x: number): string => `left: ${x - Math.min(x, width - x)}px; width: ${2 * Math.min(x, width - x)}px;`;
  const slot = (name: Slot["name"]): Slot => {
    const found = slots.find((candidate) => candidate.name === name);
    if (!found) throw new Error(`No ${name} slot.`);
    return found;
  };
  const opening = slot("opening");
  const ending = slot("end");
  const scenes = cuts.map((cut) => slot(cut.name));
  const headlines = [
    words("h-opening", COPY.opening, layout.opening.chars, "opening", seconds(opening.startMs), seconds(opening.durationMs)),
    ...scenes.map((scene) =>
      words(`h-${scene.name}`, COPY[scene.name as Mark["name"]], layout.headline.chars, "headline", seconds(scene.startMs), seconds(scene.durationMs)),
    ),
  ];
  const videos = scenes.map(
    (scene) =>
      `<video id="v-${scene.name}" class="clip cut" src="assets/cut-${scene.name}.mp4" data-start="${seconds(scene.startMs)}" data-duration="${seconds(scene.durationMs)}" data-track-index="1" muted playsinline></video>`,
  );
  const ringMarkup = rings.map((ring, at) => `<div id="ring${at}" class="ring" style="left:${(ring.x - 26).toFixed(1)}px;top:${(ring.y - 26).toFixed(1)}px"></div>`);
  // The patch's soft edge (a spread shadow of the same colour) keeps a level's difference from the video unseen.
  const camMarkup = lid
    ? [
        ...ringMarkup,
        `<div id="lid" style="position:absolute;left:${lid.rect.x}px;top:${lid.rect.y}px;width:${lid.rect.width}px;height:${lid.rect.height}px;background:${PANEL};box-shadow:0 0 24px 16px ${PANEL};opacity:0"></div>`,
      ]
    : ringMarkup;
  const lidScript = lid
    ? [
        "",
        "      // The empty chat's patch: in with the camera onto the message box, gone once it is back out.",
        `      tl.set("#lid", { opacity: 0 }, 0);`,
        `      tl.to("#lid", { opacity: 1, duration: ${seconds(MOVE_MS)}, ease: glide }, ${lid.start});`,
        `      tl.set("#lid", { opacity: 0 }, ${lid.end});`,
      ].join(NL)
    : "";
  const end = [
    `<div id="end" class="end clip" data-start="${seconds(ending.startMs)}" data-duration="${seconds(ending.durationMs)}" data-track-index="3">`,
    `<span id="end-title" class="end-title"><span class="w">${COPY.title}</span></span>`,
    `<span id="end-free" class="end-line"><span class="w">${COPY.free}</span></span>`,
    `<span id="end-account" class="end-line"><span class="w">${COPY.account}</span></span>`,
    `<span id="end-link" class="end-link"><span class="w">${escapeHtml(options.link)}</span></span>`,
    `</div>`,
  ];
  const data = {
    headlines: [
      // The opening is already faintly there on the first frame (a video's first frame is its preview), and rises.
      { id: "h-opening", start: seconds(opening.startMs) + 0.1, end: seconds(opening.startMs + opening.durationMs), rise: layout.opening.size * 0.35, from: 0.2 },
      ...scenes.map((scene) => ({
        id: `h-${scene.name}`,
        start: seconds(scene.startMs) + 0.15,
        end: seconds(scene.startMs + scene.durationMs),
        rise: layout.headline.size * 0.4,
        from: 0,
      })),
    ],
    ending: { start: seconds(ending.startMs) },
    frameIn: seconds(scenes[0]?.startMs ?? 0),
    frameOut: seconds(ending.startMs),
    moves: moves.map((move) => ({ t: seconds(move.atMs), d: seconds(move.durationMs), ...move.pose })),
    rings: rings.map((ring) => seconds(ring.atMs)),
  };
  const html = `<!doctype html>
<html lang="en" data-resolution="${options.size === "wide" ? "landscape" : "portrait"}">
  <head>
    <meta charset="UTF-8" />
    <meta name="viewport" content="width=${width}, height=${height}" />
    <script src="https://cdn.jsdelivr.net/npm/gsap@3.15.0/dist/gsap.min.js"></script>
    <style>
      @font-face { font-family: "Archivo Expanded"; src: url("assets/fonts/ArchivoExpandedTight-ExtraBold.ttf"); font-weight: 800; }
      @font-face { font-family: "Archivo"; src: url("assets/fonts/Archivo-Regular.ttf"); font-weight: 400; }
      @font-face { font-family: "JetBrains Mono"; src: url("assets/fonts/JetBrainsMono-Medium.ttf"); font-weight: 500; }
      * { margin: 0; padding: 0; box-sizing: border-box; }
      html, body { width: ${width}px; height: ${height}px; overflow: hidden; background: ${BACKGROUND}; }
      #root { position: relative; width: ${width}px; height: ${height}px; overflow: hidden; color: ${INK}; }
      #bg { position: absolute; inset: 0; background: radial-gradient(ellipse 80% 70% at 50% 42%, #1b1b18 0%, ${BACKGROUND} 62%, #0f0f0d 100%); }
      #frame { position: absolute; left: ${box.x}px; top: ${box.y}px; width: ${box.width}px; height: ${box.height}px;
        overflow: hidden; border-radius: 14px; box-shadow: 0 40px 120px rgba(0, 0, 0, 0.55), 0 0 0 1px rgba(238, 238, 235, 0.07); opacity: 0;${
          layout.fade > 0
            ? ` -webkit-mask-image: linear-gradient(to bottom, transparent 0, #000 ${layout.fadeTop ?? layout.fade}px, #000 calc(100% - ${layout.fade}px), transparent 100%)${
                layout.fadeSide > 0
                  ? `, linear-gradient(to right, transparent 0, #000 ${layout.fadeSide}px, #000 calc(100% - ${layout.fadeSide}px), transparent 100%); -webkit-mask-composite: source-in; mask-composite: intersect`
                  : ""
              };`
            : ""
        } }
      #cam { position: absolute; left: 0; top: 0; width: ${frame.width}px; height: ${frame.height}px; transform-origin: 0 0; }
      .cut { position: absolute; left: 0; top: 0; width: ${frame.width}px; height: ${frame.height}px; }
      .ring { position: absolute; width: 52px; height: 52px; border-radius: 50%; border: 2px solid rgba(238, 238, 235, 0.85);
        box-shadow: 0 0 18px rgba(238, 238, 235, 0.35); opacity: 0; }
      .opening, .headline, .end { position: absolute; display: flex; flex-direction: column; align-items: center; transform: translateY(-50%);
        font-family: "Archivo Expanded"; font-weight: 800; letter-spacing: -0.01em; text-align: center; }
      .opening { ${across(layout.opening.x)} top: ${layout.opening.y}px; font-size: ${layout.opening.size}px; line-height: 1.05; }
      .headline { ${across(layout.headline.x)} top: ${layout.headline.y}px; font-size: ${layout.headline.size}px; line-height: 1.12; }
      .end { ${across(layout.end.x)} top: ${layout.end.y}px; }
      .line, .end-title, .end-line, .end-link { display: block; white-space: nowrap; }
      .w { display: inline-block; opacity: 0; }
      .end-title { font-size: ${layout.end.title}px; line-height: 1.1; margin-bottom: ${Math.round(layout.end.title * 0.32)}px; }
      .end-line { font-family: "Archivo"; font-weight: 400; font-size: ${layout.end.line}px; line-height: 1.5; letter-spacing: 0; }
      .end-link { font-family: "JetBrains Mono"; font-weight: 500; font-size: ${layout.end.link}px; margin-top: ${Math.round(layout.end.line * 1.2)}px; letter-spacing: 0; }
    </style>
  </head>
  <body>
    <div id="root" data-composition-id="main" data-start="0" data-width="${width}" data-height="${height}" data-duration="${seconds(TOTAL_MS)}">
      <div id="bg"></div>
      <div id="frame"><div id="cam">
        ${videos.join("\n        ")}
        ${camMarkup.join("\n        ")}
      </div></div>
      ${headlines.join("\n      ")}
      ${end.join("\n      ")}
      <audio id="mix" src="assets/audio.m4a" data-start="0" data-duration="${seconds(TOTAL_MS)}" data-track-index="9" data-volume="1"></audio>
    </div>
    <script>
      window.__timelines = window.__timelines || {};
      const D = ${JSON.stringify(data)};
      // The camera's ease, cubic-bezier(.45, 0, .15, 1), solved by bisection (GSAP's core has no cubic-bezier).
      const bezier = (x1, y1, x2, y2) => {
        const at = (a, b, t) => 3 * a * t * (1 - t) * (1 - t) + 3 * b * t * t * (1 - t) + t * t * t;
        return (x) => {
          let lo = 0, hi = 1;
          for (let i = 0; i < 32; i++) { const mid = (lo + hi) / 2; if (at(x1, x2, mid) < x) lo = mid; else hi = mid; }
          return at(y1, y2, (lo + hi) / 2);
        };
      };
      const glide = bezier(0.45, 0, 0.15, 1);
      const tl = gsap.timeline({ paused: true });
      // Headlines: the words arrive one at a time, 70 ms apart, and leave together before the cut.
      for (const h of D.headlines) {
        const ws = gsap.utils.toArray("#" + h.id + " .w");
        tl.set(ws, { opacity: h.from, y: h.rise }, 0);
        ws.forEach((w, i) => tl.to(w, { opacity: 1, y: 0, duration: 0.7, ease: "power3.out" }, h.start + i * 0.07));
        tl.to(ws, { opacity: 0, y: -h.rise * 0.3, duration: 0.3, ease: "power2.in" }, h.end - 0.32);
      }
      // The end card: the name, then each line.
      ["#end-title", "#end-free", "#end-account", "#end-link"].forEach((id, i) => {
        const w = id + " .w";
        tl.set(w, { opacity: 0, y: 26 }, 0);
        tl.to(w, { opacity: 1, y: 0, duration: 0.9, ease: "power3.out" }, D.ending.start + 0.2 + i * 0.22);
      });
      // The app's frame: in with the first scene, out before the end card.
      tl.set("#frame", { opacity: 0, y: 28 }, 0);
      tl.to("#frame", { opacity: 1, y: 0, duration: 0.9, ease: "power3.out" }, D.frameIn);
      tl.to("#frame", { opacity: 0, y: -14, duration: 0.35, ease: "power2.in" }, D.frameOut - 0.35);
      // The camera.
      tl.set("#cam", { x: 0, y: 0, scale: 1 }, 0);
      for (const m of D.moves) {
        if (m.d === 0) tl.set("#cam", { x: m.x, y: m.y, scale: m.scale }, m.t);
        else tl.to("#cam", { x: m.x, y: m.y, scale: m.scale, duration: m.d, ease: glide }, m.t);
      }
      // A soft ring where each click lands.
      D.rings.forEach((t, i) => {
        const ring = "#ring" + i;
        tl.set(ring, { opacity: 0, scale: 0.4 }, 0);
        tl.set(ring, { opacity: 0.9, scale: 0.4 }, t);
        tl.to(ring, { opacity: 0, scale: 1.35, duration: 0.3, ease: "power2.out" }, t);
      });${lidScript}
      window.__timelines["main"] = tl;
    </script>
  </body>
</html>
`;
  writeFileSync(join(project, "index.html"), html);
  console.log(`slots: ${slots.map((s) => `${s.name} ${s.startMs}+${s.durationMs}`).join(", ")}`);
  console.log(`speeds: ${cuts.map((cut) => `${cut.name} ${((cut.endMs - cut.startMs) / slot(cut.name).durationMs).toFixed(2)}`).join(", ")}`);
  console.log(`sounds: ${sounds.filter((s) => s.kind === "key").length} keys, ${sounds.filter((s) => s.kind === "click").length} clicks; camera moves: ${moves.length}; rings: ${rings.length}`);
}

/** Searches `files` for this PC's names; prints what each holds, never the names. Returns how many leaks it found. */
function scan(files: string[]): number {
  const kinds: [string, string][] = [
    ["user name", userInfo().username],
    ["computer name", hostname()],
    ["profile path", process.env.USERPROFILE ?? ""],
  ];
  const needles = kinds.map(([, needle]) => needle);
  let leaks = 0;
  for (const file of files) {
    const found = findLeaks(readFileSync(file), needles);
    const named = kinds.filter(([, needle]) => found.includes(needle)).map(([kind]) => kind);
    console.log(`${file}: ${named.length ? `holds the ${named.join(", the ")}` : "clean"}`);
    leaks += named.length;
  }
  return leaks;
}

const NL = String.fromCharCode(10);
const USAGE =
  "Usage: node scripts/demo-video.ts compose --size wide|tall --take <dir> --music <file> --beats <file> --project <dir> --link <text> --keys <dir> [--music-start-ms 2000] [--offset-ms 0]" + NL +
  "       node scripts/demo-video.ts mux --video <rendered mp4> --audio <project>/assets/audio.m4a --out <mp4>" + NL +
  "       node scripts/demo-video.ts scan <files...>";

function main(argv: string[]): void {
  const [command, ...rest] = argv;
  if (command === "scan" && rest.length > 0) {
    if (scan(rest) > 0) process.exitCode = 1;
    return;
  }
  if (command === "mux") {
    const { values } = parseArgs({
      args: rest,
      options: { video: { type: "string" }, audio: { type: "string" }, out: { type: "string" } },
    });
    if (!values.video || !values.audio || !values.out) throw new Error(USAGE);
    mux(values.video, values.audio, values.out);
    return;
  }
  if (command !== "compose") throw new Error(USAGE);
  const { values } = parseArgs({
    args: rest,
    options: {
      size: { type: "string" },
      take: { type: "string" },
      music: { type: "string" },
      beats: { type: "string" },
      project: { type: "string" },
      link: { type: "string" },
      keys: { type: "string" },
      "music-start-ms": { type: "string" },
      "offset-ms": { type: "string" },
    },
  });
  const { size, take, music, beats, project, link, keys } = values;
  const musicStartMs = Number(values["music-start-ms"] ?? "2000");
  const offsetMs = Number(values["offset-ms"] ?? "0");
  if ((size !== "wide" && size !== "tall") || !take || !music || !beats || !project || !link || !keys) throw new Error(USAGE);
  if (!Number.isFinite(musicStartMs) || musicStartMs < 0 || !Number.isFinite(offsetMs)) throw new Error(USAGE);
  compose({ size, take, music, beats, project, link, keys, musicStartMs, offsetMs });
}

if (process.argv[1] && resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  try {
    main(process.argv.slice(2));
  } catch (error: unknown) {
    console.error(error instanceof Error ? error.message : String(error));
    process.exitCode = 1;
  }
}
