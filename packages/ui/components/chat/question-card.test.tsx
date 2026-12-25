// @vitest-environment happy-dom
import { act, type ReactNode } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { Bot, Message } from "@tjommie/protocol";
import { RoomPost } from "../room/room-post";
import { Composer } from "./composer";
import { MessageView } from "./message-view";

Reflect.set(globalThis, "IS_REACT_ACT_ENVIRONMENT", true);
const daemon = vi.hoisted(() => ({ call: vi.fn(), request: vi.fn() }));
vi.mock("@/lib/connection", () => ({ daemon: () => ({ call: daemon.call }), request: daemon.request }));

const scout = { id: "b1", name: "Scout", color: "blue", shape: "circle", state: "idle", provider: "claude", limitedUntil: null } as Bot;
const message = (id: string, author: string, body: string, data: Message["data"] = null): Message => ({
  id, conversationId: "c1", author, kind: "text", body, data, status: "done", createdAt: "2026-10-25T09:00:00.000Z",
});
const asked = message("q1", "b1", "Which day?\n1. Monday\n2. Friday", { question: { text: "Which day?\nPick one.", options: ["Monday", "Friday"] } });
const chat = (messages: Message[]): ReactNode => <MessageView message={asked} bot={scout} bots={[scout]} conversationId="b1" messages={messages} />;
const room = (messages: Message[]): ReactNode => <RoomPost message={asked} messages={messages} bots={[scout]} members={[scout]} onOpenExchange={() => {}} />;

const roots: Root[] = [];
async function mount(node: ReactNode): Promise<Root> {
  const root = createRoot(document.body.appendChild(document.createElement("div")));
  roots.push(root);
  await act(async () => root.render(node));
  return root;
}
const option = (label: string): HTMLButtonElement => {
  const found = document.querySelector<HTMLButtonElement>(`button[aria-label="${label}"]`);
  if (!found) throw new Error(`No ${label}`);
  return found;
};
const tap = (button: HTMLButtonElement): Promise<void> => act(async () => button.click());
const folded = (): boolean => document.querySelector("[data-slot=question-options]")?.hasAttribute("inert") ?? false;

beforeEach(() => {
  daemon.call.mockReset().mockResolvedValue({});
  daemon.request.mockReset().mockResolvedValue({});
});
afterEach(async () => {
  for (const root of roots.splice(0)) await act(async () => root.unmount());
  document.body.replaceChildren();
});

describe("an open question", () => {
  it("shows the question once, with a lettered button for each option", async () => {
    await mount(chat([asked]));
    expect(document.body.textContent).toContain("Which day?\nPick one.");
    expect(document.body.textContent).not.toContain("1. Monday"); // the words for older apps
    expect(option("A: Monday").className).toContain("min-h-12");
    expect(option("B: Friday").type).toBe("button");
    expect(folded()).toBe(false);
  });

  it("sends the tapped option as your message in a chat", async () => {
    await mount(chat([asked]));
    await tap(option("B: Friday"));
    expect(daemon.call).toHaveBeenCalledExactlyOnceWith("chat.send", { botId: "b1", text: "Friday", files: [] });
  });

  it("sends it in a room with the asking agent's name in front", async () => {
    await mount(room([asked]));
    await tap(option("A: Monday"));
    expect(daemon.request).toHaveBeenCalledExactlyOnceWith("room.post", { roomId: "c1", text: "@Scout, Monday" });
    expect(daemon.call).not.toHaveBeenCalled();
  });

  it("is a plain post, with no buttons, once its agent has left the room", async () => {
    await mount(<RoomPost message={asked} messages={[asked]} bots={[scout]} members={[]} onOpenExchange={() => {}} />);
    expect(document.body.textContent).toContain("Which day?");
    expect(document.body.textContent).toContain("Scout");
    expect(document.querySelector("button")).toBeNull();
  });

  it("turns the buttons off while sending, and sends once", async () => {
    daemon.call.mockReturnValue(new Promise(() => {}));
    await mount(chat([asked]));
    await tap(option("A: Monday"));
    await tap(option("B: Friday"));
    expect(option("A: Monday").disabled).toBe(true);
    expect(option("B: Friday").disabled).toBe(true);
    expect(daemon.call).toHaveBeenCalledTimes(1);
  });

  it("says why a send failed, and gives the buttons back", async () => {
    daemon.call.mockRejectedValue(new Error("Not connected"));
    await mount(chat([asked]));
    await tap(option("A: Monday"));
    expect(document.querySelector('[role="alert"]')?.textContent).toContain("Not connected");
    expect(option("A: Monday").disabled).toBe(false);
    expect(document.activeElement?.getAttribute("aria-label")).toBe("Question from Scout");
  });

  it("keeps focus on the card when the tapped option folds away, and shows no error there", async () => {
    daemon.call.mockRejectedValue(new Error("Reply lost"));
    const root = await mount(chat([asked]));
    option("A: Monday").focus();
    await tap(option("A: Monday"));
    await act(async () => root.render(chat([asked, message("m1", "you", "Monday")])));
    expect(document.activeElement?.getAttribute("aria-label")).toBe("Question from Scout");
    expect(document.querySelector('[role="alert"]')).toBeNull();
  });

  it("puts the cursor in the message box on Something else", async () => {
    await mount(
      <section>
        {chat([asked])}
        <Composer bot={scout} messages={[asked]} />
      </section>,
    );
    const field = document.querySelector("textarea");
    expect(field?.placeholder).toBe("Type your answer, or talk about something else");
    const other = [...document.querySelectorAll("button")].find((each) => each.textContent === "Something else");
    if (!other) throw new Error("No Something else");
    await tap(other);
    expect(document.activeElement).toBe(field);
    expect(daemon.call).not.toHaveBeenCalled();
  });
});

describe("an answered question", () => {
  it("folds to the chosen option once your answer arrives", async () => {
    const root = await mount(chat([asked]));
    await act(async () => root.render(chat([asked, message("m1", "you", "Friday")])));
    expect(folded()).toBe(true);
    expect(document.querySelector("[data-slot=question-answer]")?.textContent).toBe("Friday");
    expect(document.querySelector("[data-slot=question-answer]")?.parentElement?.textContent).toBe("You chose Friday");
  });

  it("from history is folded from the start, and says when you used your own words", async () => {
    await mount(chat([asked, message("m1", "you", "3 days")]));
    expect(folded()).toBe(true);
    expect(document.querySelector("[data-slot=question-answer]")?.textContent).toBe("You answered in your own words");
  });

  it("drops the hint in the message box", async () => {
    await mount(<Composer bot={scout} messages={[asked, message("m1", "you", "Monday")]} />);
    expect(document.querySelector("textarea")?.placeholder).toBe("Message Scout");
  });
});
