// @vitest-environment happy-dom
import { act, createElement } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { createAssistant } from "../../features/assistants/model/assistant";
import { loadAssistantsEnabled } from "../../features/settings/model/settings";
import { AssistantRailSection } from "./AssistantRailSection";

let root: Root;
let container: HTMLElement;
beforeEach(() => {
  vi.stubGlobal("IS_REACT_ACT_ENVIRONMENT", true);
  const stored = new Map<string, string>();
  vi.stubGlobal("localStorage", {
    getItem: (key: string) => stored.get(key) ?? null,
    setItem: (key: string, value: string) => stored.set(key, value),
    removeItem: (key: string) => stored.delete(key),
  });
  container = document.createElement("div");
  document.body.append(container);
  root = createRoot(container);
});
afterEach(() => {
  act(() => root.unmount());
  container.remove();
  vi.unstubAllGlobals();
});

function render(props: Partial<Parameters<typeof AssistantRailSection>[0]> = {}) {
  const onCreate = vi.fn();
  act(() =>
    root.render(
      createElement(AssistantRailSection, {
        states: new Map(),
        onOpen: () => {},
        onCreate,
        onDelete: () => {},
        ...props,
      }),
    ),
  );
  return onCreate;
}

const intro = () => document.body.querySelector('[aria-label="Meet Assistants"]');
const button = (label: string) =>
  [...document.body.querySelectorAll("button")].find(
    (entry) => entry.textContent === label,
  )!;

it("shows the intro card in place of the list while there is no assistant", () => {
  const onCreate = render();
  expect(intro()).not.toBeNull();
  expect(container.querySelector('[aria-label="New assistant"]')).toBeNull();

  act(() => button("Create assistant").click());
  expect(onCreate).toHaveBeenCalledOnce();
});

it("turns assistants off from the intro's switch", () => {
  render();
  act(() => container.querySelector<HTMLElement>('[role="switch"]')!.click());
  expect(loadAssistantsEnabled()).toBe(false);
});

it("lists assistants once there are some, with the plus in the header", () => {
  createAssistant();
  render();
  expect(intro()).toBeNull();
  expect(container.querySelectorAll('[aria-label="New assistant"]')).toHaveLength(1);
});

it("counts an assistant's unread replies, except the one open", () => {
  const assistant = createAssistant();
  const badge = () => container.querySelector("[data-assistant-unread]");
  render({ unseenCounts: new Map([[assistant.id, 3]]) });
  expect(badge()?.textContent).toBe("3");
  expect(
    container.querySelector(`[aria-label*="3 new replies"]`),
  ).not.toBeNull();

  render({ unseenCounts: new Map([[assistant.id, 120]]) });
  expect(badge()?.textContent).toBe("99+");

  render({ activeId: assistant.id, unseenCounts: new Map([[assistant.id, 3]]) });
  expect(badge()).toBeNull();
});
