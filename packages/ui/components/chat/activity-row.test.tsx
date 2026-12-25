// @vitest-environment happy-dom
import { readFileSync } from "node:fs";
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import type { ActivityItem } from "@tjommie/protocol";
import { afterEach, beforeEach, expect, it } from "vitest";
import { initialState, type Connection } from "@/lib/state";
import { update } from "@/lib/store";
import { ActivityRow } from "./activity-row";

const step = (id: string, summary: string, status: ActivityItem["status"]): ActivityItem => ({ id, name: "Read", summary, status });

let container: HTMLElement, root: Root;
beforeEach(() => {
  Reflect.set(globalThis, "IS_REACT_ACT_ENVIRONMENT", true);
  container = document.body.appendChild(document.createElement("div"));
  root = createRoot(container);
  update(() => ({ ...initialState, connection: { status: "ready" } }));
});
afterEach(async () => {
  await act(async () => root.unmount());
  container.remove();
});

const connect = (connection: Connection) => act(async () => update((state) => ({ ...state, connection })));
const show = (items: ActivityItem[], live = true) => act(async () => root.render(<ActivityRow items={items} live={live} />));
const line = () => container.querySelector("button")!;
const sweeps = () => container.querySelector(".sweep") !== null;
const press = () => act(async () => {
  line().click();
  await new Promise((resolve) => setTimeout(resolve, 50));
});

it("says the newest running step's words, and changes the moment that step ends", async () => {
  await show([step("a", "Read the schema", "running"), step("b", "Run cargo", "running"), step("c", "List files", "done")]);
  expect(line().textContent).toBe("Run cargo, Running");
  expect(sweeps()).toBe(true);
  await show([step("a", "Read the schema", "running"), step("b", "Run cargo", "done"), step("c", "List files", "done")]);
  expect(line().textContent).toBe("Read the schema, Running");
  await show([step("a", "Read the schema", "done"), step("b", "Run cargo", "done"), step("c", "List files", "done")]);
  expect(line().textContent).toBe("3 steps");
  expect(sweeps()).toBe(false);
});

it("counts the steps, and the failed ones", async () => {
  await show([step("a", "Read", "done")], false);
  expect(line().textContent).toBe("1 step");
  await show([step("a", "Read", "done"), step("b", "Edit", "failed"), step("c", "Run", "done")], false);
  expect(line().textContent).toBe("3 steps, 1 failed");
});

it("shows no running step once the message is no longer being written", async () => {
  await show([step("a", "Read", "done"), step("b", "Run cargo", "running")], false);
  expect(line().textContent).toBe("2 steps, 1 failed");
  expect(sweeps()).toBe(false);
  await press();
  expect(container.querySelector('[aria-label="Running"]')).toBeNull();
  expect(container.querySelector('[aria-label="Failed"]')).not.toBeNull();
});

it.each<Connection>([{ status: "reconnecting" }, { status: "offline", reason: "host_offline" }])("rests a running step while the app is $status, and moves it again after", async (away) => {
  await show([step("a", "Read", "done"), step("b", "Run cargo", "running")]);
  await press();
  await connect(away);
  expect(line().textContent).toBe("Run cargo");
  expect(sweeps()).toBe(false);
  expect(container.querySelectorAll("li")[1]?.textContent).toBe("Run cargo");
  expect(container.querySelector("li .animate-spin")).toBeNull();
  expect(container.querySelector('[aria-label="Running"], [aria-label="Failed"]')).toBeNull();
  await connect({ status: "ready" });
  expect(line().textContent).toBe("Run cargo, Running");
  expect(sweeps()).toBe(true);
  expect(container.querySelector('li .animate-spin[aria-label="Running"]')).not.toBeNull();
});

it("starts closed, opens the full list and closes it again", async () => {
  await show([step("a", "Read the schema", "done"), step("b", "Run cargo", "failed")], false);
  expect(line().getAttribute("aria-expanded")).toBe("false");
  expect(container.querySelector("li")).toBeNull();
  await press();
  expect(line().getAttribute("aria-expanded")).toBe("true");
  expect([...container.querySelectorAll("li")].map((row) => row.textContent)).toEqual(["Read the schema", "Run cargo"]);
  await press();
  expect(line().getAttribute("aria-expanded")).toBe("false");
  expect(container.querySelector("li")).toBeNull();
});

it("sweeps only where the system doesn't ask for reduced motion", () => {
  const css = readFileSync("packages/ui/app/globals.css", "utf8");
  const rule = css.indexOf(".sweep {");
  expect(rule).toBeGreaterThan(-1);
  expect(css.indexOf(".sweep {", rule + 1)).toBe(-1);
  expect(css.lastIndexOf("@media", rule)).toBe(css.lastIndexOf("@media (prefers-reduced-motion: no-preference) {", rule));
  expect(css.slice(css.lastIndexOf("@media", rule), rule)).not.toMatch(/^}/m);
});
