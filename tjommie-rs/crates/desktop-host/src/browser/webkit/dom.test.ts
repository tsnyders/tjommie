// @vitest-environment happy-dom
// The page side of the Mac browser's shim (dom.js), in a DOM without WebKit: the raw facts it hands Rust for the
// accessibility tree, that a password's value never leaves the page, and the shape of its network and console events.
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { beforeAll, beforeEach, describe, expect, it } from "vitest";

interface Fact {
  id: number;
  tag: string;
  name: string;
  children: number[];
  role?: string;
  type?: string;
  value?: string;
  password?: boolean;
  checked?: boolean | "mixed";
  level?: number;
  required?: boolean;
}

interface Dom {
  ax(depth: number, limit: number): Fact[];
  id(node: Node): number;
}

interface Posted {
  event: string;
  params: Record<string, unknown>;
}

const SOURCE = readFileSync(join(import.meta.dirname, "dom.js"), "utf8");
const posted: Posted[] = [];
let dom: Dom;

beforeAll(async () => {
  Object.assign(globalThis, {
    webkit: { messageHandlers: { tjBinding: { postMessage: (text: string) => posted.push(JSON.parse(text) as Posted) } } },
    fetch: async () => new Response("<title>Second page</title>", { status: 200, headers: { "content-type": "text/html" } }),
  });
  new Function(SOURCE)();
  dom = Reflect.get(globalThis, Symbol.for("tjommie.dom")) as Dom;
});

beforeEach(() => {
  posted.length = 0;
});

describe("dom.js", () => {
  it("gives the form's controls the facts Rust maps to Chrome's roles and names", () => {
    document.body.innerHTML = `
      <h2>Sign in</h2>
      <label for="user">Name</label><input id="user" value="Synthetic" required>
      <label>Password <input id="secret" type="password" value="never-shown"></label>
      <input type="checkbox" aria-label="Remember me" checked>
      <button>Save</button>
      <input type="hidden" value="gone">`;
    const facts = dom.ax(99, 500);
    const by = (tag: string, type?: string) => facts.find((fact) => fact.tag === tag && (type === undefined || fact.type === type));
    expect(facts[0]?.tag).toBe("#document");
    expect(by("h2")).toMatchObject({ name: "Sign in", level: 2 });
    expect(by("input", "text")).toMatchObject({ name: "Name", value: "Synthetic", required: true });
    expect(by("input", "checkbox")).toMatchObject({ name: "Remember me", checked: true });
    expect(by("button")).toMatchObject({ name: "Save" });
    expect(by("input", "hidden")).toBeUndefined();
    const password = by("input", "password");
    expect(password).toMatchObject({ password: true });
    expect(password?.value).toBeUndefined();
    expect(JSON.stringify(facts)).not.toContain("never-shown");
  });

  it("keeps a node's id across calls", () => {
    document.body.innerHTML = "<button id=b>Go</button>";
    const button = document.getElementById("b") as HTMLButtonElement;
    expect(dom.id(button)).toBe(dom.id(button));
    expect(dom.ax(99, 500).some((fact) => fact.id === dom.id(button))).toBe(true);
  });

  it("reports a fetch as Chrome's Network events", async () => {
    await fetch("/second.html?fetched=1", { headers: { authorization: "Bearer x" } });
    await new Promise((done) => setTimeout(done, 0));
    const sent = posted.find((item) => item.event === "Network.requestWillBeSent");
    const answered = posted.find((item) => item.event === "Network.responseReceived");
    expect(sent?.params).toMatchObject({ type: "Fetch", request: { method: "GET", headers: { authorization: "Bearer x" } } });
    expect(String((sent?.params.request as { url: string }).url)).toContain("second.html?fetched=1");
    expect(answered?.params).toMatchObject({ requestId: sent?.params.requestId, response: { status: 200, headers: { "content-type": "text/html" } } });
  });

  it("reports console calls as Chrome's console events", () => {
    console.error("error-message");
    const call = posted.find((item) => item.event === "Runtime.consoleAPICalled");
    expect(call?.params).toMatchObject({ type: "error", args: [{ type: "string", value: "error-message" }] });
  });
});
