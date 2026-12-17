// The page recorder's pure parts: which fields are secret, and how events become messages to the helper.
// No DOM types here (the root tsconfig has no DOM lib); recorder.js passes real elements and timers in.

/** Flush pending events this often (ms): SP8 used 50–100 ms batches. */
export const FLUSH_MS = 75;
/** One message to the helper is at most this many UTF-8 bytes; the helper rejects bigger ones. */
export const MESSAGE_BYTES = 1_000_000;
/** Flush early once this much is pending, so one batch rarely needs splitting. */
export const FLUSH_BYTES = 512 * 1024;
/** A whole batch (a full snapshot, usually) bigger than this goes to the phone as pictures instead. Under the
 * daemon's 8 MB body limit with room for the wrapper; the phone's own limit is 8 MB. */
export const BATCH_BYTES = 7 * 1024 * 1024;
/** rrweb event types. */
export const FULL_SNAPSHOT = 2;
export const META = 4;
/** Text inside these elements is masked by rrweb before an event is built. */
export const MASK_TEXT_SELECTOR = "[data-tj-mask]";

/** The parts of an input, textarea or select element masking looks at. */
export interface FieldLike {
  readonly type?: unknown;
  readonly name?: unknown;
  readonly id?: unknown;
  getAttribute(name: string): string | null;
  closest?(selector: string): unknown;
}

const SECRET_AUTOCOMPLETE = /(^|\s)(cc-[a-z-]+|one-time-code|current-password|new-password)(\s|$)/;
// Card number, security code and expiry fields named the usual ways: cardnumber, card_number, cc-num, cvc, cvv2, csc,
// securityCode, card-expiry.
const CARD_NAME =
  /card.?(num|no(?![a-z])|code|cvc|cvv|exp|security|verif)|(^|[^a-z])cc.?(num|no(?![a-z])|cvc|cvv|csc|exp)|(^|[^a-z0-9])(cvc|cvv2?|csc|cvn)([^a-z0-9]|$)|security.?code/;

const text = (value: unknown): string => (typeof value === "string" ? value.toLowerCase() : "");

/** True when a field's value must never leave the page: passwords, one-time codes, card fields, `data-tj-mask`. */
export function isSecretField(field: FieldLike): boolean {
  if (text(field.type) === "password") return true;
  if (SECRET_AUTOCOMPLETE.test(text(field.getAttribute("autocomplete")))) return true;
  if (field.closest ? field.closest(MASK_TEXT_SELECTOR) : field.getAttribute("data-tj-mask") !== null) return true;
  return CARD_NAME.test(`${text(field.name)} ${text(field.id)}`);
}

/** What the phone sees of a field's value. `seen` keeps a field secret after a page turns a password field into a
 * text field (a "show password" button). Hidden inputs (tokens) are never sent. */
export function maskValue(value: string, field: FieldLike, seen: { has(field: FieldLike): boolean; add(field: FieldLike): unknown }): string {
  if (text(field.type) === "hidden") return "";
  if (seen.has(field) || isSecretField(field)) {
    seen.add(field);
    return "*".repeat(value.length);
  }
  return value;
}

/** UTF-8 length of a string without encoding it. */
export function utf8Length(value: string): number {
  let bytes = 0;
  for (let i = 0; i < value.length; i++) {
    const code = value.charCodeAt(i);
    if (code < 0x80) bytes += 1;
    else if (code < 0x800) bytes += 2;
    else if (code >= 0xd800 && code <= 0xdbff && i + 1 < value.length) {
      const next = value.charCodeAt(i + 1);
      if (next >= 0xdc00 && next <= 0xdfff) {
        bytes += 4;
        i++;
      } else bytes += 3;
    } else bytes += 3;
  }
  return bytes;
}

/** A batch too big for one message goes as `part:<id>:<index>:<count>:<slice>` messages, each at most `limit` bytes,
 * never cutting a surrogate pair; the helper joins them in order. */
export function splitParts(body: string, id: number, limit = MESSAGE_BYTES): string[] {
  const room = Math.floor((limit - 64) / 3); // UTF-16 units per part: at most 3 UTF-8 bytes each
  const slices: string[] = [];
  for (let at = 0; at < body.length; ) {
    let end = Math.min(at + room, body.length);
    const last = body.charCodeAt(end - 1);
    if (end < body.length && last >= 0xd800 && last <= 0xdbff) end--;
    slices.push(body.slice(at, end));
    at = end;
  }
  return slices.map((slice, index) => `part:${id}:${index}:${slices.length}:${slice}`);
}

export interface BatcherHost {
  post(message: string): void;
  later(run: () => void, ms: number): void;
  fallback(reason: string): void;
}

/** Collects serialized rrweb events and posts them as batches. A Meta event (a snapshot starts) closes the batch
 * before it, so a snapshot batch always starts with Meta + FullSnapshot. After a batch too big to send, events are
 * dropped until the next snapshot: the phone has gone back to pictures. */
export class Batcher {
  readonly #host: BatcherHost;
  #events: string[] = [];
  #bytes = 0;
  #timer = false;
  #parts = 0;
  #dropping = false;

  constructor(host: BatcherHost) {
    this.#host = host;
  }

  add(type: number, json: string): void {
    if (type === META) {
      this.flush();
      this.#dropping = false;
    }
    if (this.#dropping) return;
    this.#events.push(json);
    this.#bytes += utf8Length(json) + 1;
    if (this.#bytes >= FLUSH_BYTES && type !== META) this.flush();
    else if (!this.#timer) {
      this.#timer = true;
      this.#host.later(() => {
        this.#timer = false;
        this.flush();
      }, FLUSH_MS);
    }
  }

  flush(): void {
    if (this.#events.length === 0) return;
    const body = `{"t":"batch","events":[${this.#events.join(",")}]}`;
    this.#events = [];
    this.#bytes = 0;
    const bytes = utf8Length(body);
    if (bytes > BATCH_BYTES) {
      this.#dropping = true;
      this.#host.fallback("too-large");
    } else if (bytes <= MESSAGE_BYTES) this.#host.post(body);
    else for (const part of splitParts(body, ++this.#parts)) this.#host.post(part);
  }
}
