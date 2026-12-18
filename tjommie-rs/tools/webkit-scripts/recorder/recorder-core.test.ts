import { describe, expect, it } from "vitest";
import { BATCH_BYTES, Batcher, FULL_SNAPSHOT, META, MESSAGE_BYTES, isSecretField, maskValue, splitParts, utf8Length } from "./recorder-core.ts";
import type { FieldLike } from "./recorder-core.ts";

function field(props: { type?: string; name?: string; id?: string; attrs?: Record<string, string>; masked?: boolean }): FieldLike {
  return {
    type: props.type ?? "text",
    name: props.name ?? "",
    id: props.id ?? "",
    getAttribute: (name) => props.attrs?.[name] ?? null,
    closest: () => (props.masked ? {} : null),
  };
}

describe("masking", () => {
  it("masks passwords, one-time codes, card fields and data-tj-mask", () => {
    expect(isSecretField(field({ type: "password" }))).toBe(true);
    expect(isSecretField(field({ attrs: { autocomplete: "one-time-code" } }))).toBe(true);
    expect(isSecretField(field({ attrs: { autocomplete: "section-pay cc-number" } }))).toBe(true);
    expect(isSecretField(field({ attrs: { autocomplete: "current-password" } }))).toBe(true);
    for (const name of ["cardnumber", "card_number", "cc-num", "cvc", "billing[cvv2]", "securityCode", "card-expiry", "credit_card_no"]) {
      expect(isSecretField(field({ name })), name).toBe(true);
    }
    expect(isSecretField(field({ masked: true }))).toBe(true);
  });

  it("leaves ordinary fields alone", () => {
    for (const name of ["email", "search", "q", "account", "discount_code", "card_note", "postcode", "scorecard_title"]) {
      expect(isSecretField(field({ name })), name).toBe(false);
    }
    expect(isSecretField(field({ attrs: { autocomplete: "email" } }))).toBe(false);
  });

  it("keeps a revealed password masked and never sends hidden inputs", () => {
    const seen = new WeakSet<FieldLike>();
    const password = { type: "password", name: "pw", id: "", getAttribute: () => null, closest: () => null };
    expect(maskValue("hunter2", password, seen)).toBe("*******");
    password.type = "text"; // the page's "show password" button
    expect(maskValue("hunter2", password, seen)).toBe("*******");
    expect(maskValue("token-value", field({ type: "hidden" }), seen)).toBe("");
    expect(maskValue("hello", field({ name: "q" }), seen)).toBe("hello");
  });
});

describe("message size", () => {
  it("counts UTF-8 bytes", () => {
    for (const sample of ["abc", "é", "€", "😀", "a😀b", "\ud83d", "x\udc00"]) expect(utf8Length(sample), sample).toBe(Buffer.byteLength(sample));
  });

  it("splits a big body into parts within the limit, never through a surrogate pair", () => {
    const body = "😀".repeat(3000) + "x".repeat(5000);
    const parts = splitParts(body, 7, 4096);
    let joined = "";
    parts.forEach((part, index) => {
      expect(utf8Length(part)).toBeLessThanOrEqual(4096);
      const match = /^part:7:(\d+):(\d+):/.exec(part);
      expect(match?.[1]).toBe(String(index));
      expect(match?.[2]).toBe(String(parts.length));
      const slice = part.slice(match?.[0].length ?? 0);
      expect(Buffer.from(slice, "utf8").toString("utf8")).toBe(slice); // no lone surrogate
      joined += slice;
    });
    expect(joined).toBe(body);
  });
});

function harness() {
  const posted: string[] = [];
  const fallbacks: string[] = [];
  const timers: (() => void)[] = [];
  const batcher = new Batcher({ post: (message) => posted.push(message), later: (run) => timers.push(run), fallback: (reason) => fallbacks.push(reason) });
  const tick = () => timers.splice(0).forEach((run) => run());
  return { batcher, posted, fallbacks, tick };
}

const event = (type: number, extra = "") => JSON.stringify({ type, timestamp: 1, data: { extra } });

describe("batching", () => {
  it("posts events together on the timer", () => {
    const { batcher, posted, tick } = harness();
    batcher.add(3, event(3));
    batcher.add(3, event(3));
    expect(posted).toEqual([]);
    tick();
    expect(posted).toHaveLength(1);
    expect(JSON.parse(posted[0] ?? "")).toMatchObject({ t: "batch", events: [{ type: 3 }, { type: 3 }] });
  });

  it("starts a snapshot batch at Meta, so the snapshot batch begins with Meta then FullSnapshot", () => {
    const { batcher, posted, tick } = harness();
    batcher.add(3, event(3));
    batcher.add(META, event(META));
    batcher.add(FULL_SNAPSHOT, event(FULL_SNAPSHOT));
    tick();
    expect(posted.map((message) => (JSON.parse(message) as { events: { type: number }[] }).events.map((e) => e.type))).toEqual([[3], [META, FULL_SNAPSHOT]]);
  });

  it("sends a batch over one message as parts that join back to the batch", () => {
    const { batcher, posted, tick } = harness();
    batcher.add(META, event(META));
    batcher.add(FULL_SNAPSHOT, event(FULL_SNAPSHOT, "x".repeat(MESSAGE_BYTES * 2)));
    tick();
    expect(posted.length).toBeGreaterThan(2);
    expect(posted.every((message) => message.startsWith("part:1:") && utf8Length(message) <= MESSAGE_BYTES)).toBe(true);
    const joined = posted.map((message) => message.replace(/^part:\d+:\d+:\d+:/, "")).join("");
    expect((JSON.parse(joined) as { events: unknown[] }).events).toHaveLength(2);
  });

  it("falls back on a batch too big to send and drops events until the next snapshot", () => {
    const { batcher, posted, fallbacks, tick } = harness();
    batcher.add(META, event(META));
    batcher.add(FULL_SNAPSHOT, event(FULL_SNAPSHOT, "x".repeat(BATCH_BYTES)));
    tick();
    expect(fallbacks).toEqual(["too-large"]);
    expect(posted).toEqual([]);
    batcher.add(3, event(3));
    tick();
    expect(posted).toEqual([]);
    batcher.add(META, event(META));
    tick();
    expect(posted).toHaveLength(1);
  });
});
