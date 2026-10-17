// @vitest-environment happy-dom
import { afterEach, expect, it, vi } from "vitest";

afterEach(() => {
  vi.unstubAllGlobals();
  vi.resetModules();
});

function stubStorage(entries: [string, string][]) {
  const stored = new Map(entries);
  vi.stubGlobal("localStorage", {
    getItem: (key: string) => stored.get(key) ?? null,
    setItem: (key: string, value: string) => stored.set(key, value),
    removeItem: (key: string) => stored.delete(key),
  });
  return stored;
}

it("turns each project's Assistant into one of its own that works on that project", async () => {
  const stored = stubStorage([
    ["supercode:project-agents", JSON.stringify({ "/code/app": "chat-1" })],
    [
      "supercode:project-agent-profiles",
      JSON.stringify({
        "/code/app": { name: "Skull", claim: "claimed" },
        "/code/site": { claim: "claimed" },
        "/code/off": { claim: "declined" },
      }),
    ],
    ["supercode:tab-group:mascots", JSON.stringify({ "/code/app": "skull" })],
  ]);
  const { isAssistantSession, listAssistants, assistantForSession } = await import("./assistant");

  const assistants = listAssistants();
  expect(assistants.map((assistant) => assistant.projects)).toEqual([
    ["/code/app"],
    ["/code/site"],
  ]);
  expect(assistantForSession("chat-1")).toMatchObject({
    name: "Skull",
    mascot: "skull",
    projects: ["/code/app"],
    legacyProject: "/code/app",
  });
  expect(isAssistantSession("chat-1")).toBe(true);
  expect(assistants[1].sessionId).toBeUndefined();
  expect(
    [...stored.keys()].filter((key) => /agent|assistants|profiles/.test(key)),
  ).toEqual([]);
});

it("migrates only once, so a deleted Assistant stays deleted", async () => {
  stubStorage([["supercode:assistants", JSON.stringify({ "/code/app": "chat-1" })]]);
  const assistant = await import("./assistant");
  const [only] = assistant.listAssistants();
  assistant.removeAssistant(only.id);
  vi.resetModules();
  const again = await import("./assistant");
  expect(again.listAssistants()).toEqual([]);
});
