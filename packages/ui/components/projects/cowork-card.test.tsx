// @vitest-environment happy-dom
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import type { CoworkView } from "../../../protocol/src/cowork";
import { request } from "@/lib/connection";
import { CoworkCard } from "./cowork-card";

Reflect.set(globalThis, "IS_REACT_ACT_ENVIRONMENT", true);
vi.mock("@/lib/connection", () => ({ request: vi.fn(), daemon: () => ({ subscribe: () => () => {} }) }));
const requested = vi.mocked(request);

const settings = { enabled: true, name: "Clyde", remote: "origin", id: "clyde0000000001" };
const sam = { id: "sam00001", name: "Sam", state: "friend" as const, updatedAt: "2026-11-13T10:00:00.000Z", idle: false,
  work: [{ task: "Signup form", branch: "tjommie/s1", base: "main", files: ["src/login.ts"] }], branches: [{ name: "feat/signup", files: ["src/login.ts", "src/signup.ts"] }], overlap: ["src/login.ts"] };
const me = { name: "Clyde369", work: [{ task: "Welcome back greeting", branch: "tjommie/4f5cf097", base: "main", files: ["src/login.ts"] }],
  branches: [{ name: "clyde369/welcome-back", files: ["src/login.ts"] }] };
const view = (patch: Partial<CoworkView>): CoworkView => ({ projectId: "p", settings, me: null, friends: [], lastSyncAt: "2026-11-13T10:00:00.000Z", problem: null, ...patch });

let root: Root, host: HTMLDivElement;
beforeEach(() => { host = document.createElement("div"); document.body.append(host); root = createRoot(host); requested.mockReset(); });
afterEach(() => { act(() => root.unmount()); host.remove(); });
async function show(value: CoworkView): Promise<void> {
  requested.mockImplementation(async (method) => method === "cowork.get" ? value : value);
  await act(async () => { root.render(<CoworkCard projectId="p" connected />); });
}
const button = (label: string): HTMLButtonElement => [...host.querySelectorAll("button")].find((item) => item.textContent === label)!;

it("offers to turn CoWork on and explains what is shared", async () => {
  await show(view({ settings: null }));
  expect(host.textContent).toContain("Work alongside a friend on this repository.");
  await act(async () => { button("Turn on CoWork").click(); });
  expect(host.textContent).toContain("Your task titles, branch names and changed file paths are pushed to origin, where anyone with access to the repository can read them.");
});

it("asks before trusting a new friend and approves on Add", async () => {
  await show(view({ friends: [{ ...sam, state: "pending", overlap: [] }] }));
  expect(host.textContent).toContain("Add Sam as a friend?");
  await act(async () => { button("Add").click(); });
  expect(requested).toHaveBeenCalledWith("cowork.setFriend", { projectId: "p", friendId: "sam00001", state: "friend" });
});

it("shows a friend's task, GitHub branch and the files you both change", async () => {
  await show(view({ friends: [sam] }));
  expect(host.textContent).toContain("Signup form");
  expect(host.textContent).toContain("feat/signup");
  expect(host.querySelector("[aria-label=\"Sam\"] [data-both]")?.textContent).toContain("src/login.ts");
});

it("puts what you are doing next to what each friend is doing and flags shared files", async () => {
  await show(view({ me, friends: [sam] }));
  const you = host.querySelector("[aria-label=\"You\"]"), friend = host.querySelector("[aria-label=\"Sam\"]");
  expect(you?.textContent).toContain("Clyde369");
  expect(you?.textContent).toContain("Welcome back greeting");
  expect(you?.textContent).toContain("clyde369/welcome-back");
  expect(friend?.textContent).toContain("Signup form");
  expect(friend?.textContent).toContain("feat/signup");
  expect(you?.querySelector("[data-both]")?.textContent).toContain("src/login.ts");
  expect(friend?.querySelector("[data-both]")?.textContent).toContain("src/login.ts");
  expect(host.querySelector("[role=status]")?.textContent).toContain("You and Sam are both changing src/login.ts");
});

it("reports a sync problem as an alert", async () => {
  await show(view({ problem: "Could not read from remote repository." }));
  expect(host.querySelector("[role=alert]")?.textContent).toContain("Could not read from remote repository.");
});
