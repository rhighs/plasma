// @vitest-environment happy-dom
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import {
  addAssistantProject,
  createAssistant,
  findAssistant,
  listAssistants,
  assistantLook,
  assistantProjectsPhrase,
  assistantWorksOn,
  removeAssistant,
  removeAssistantProject,
  reorderAssistants,
} from "./assistant";
import { assistantBackgroundKey, assistantChatBackground } from "./assistantBackground";
import { saveProjectChatBackgroundSettings } from "../../projects/model/projectChatBackground";

beforeEach(() => {
  const stored = new Map<string, string>();
  vi.stubGlobal("localStorage", {
    getItem: (key: string) => stored.get(key) ?? null,
    setItem: (key: string, value: string) => stored.set(key, value),
    removeItem: (key: string) => stored.delete(key),
  });
});
afterEach(() => vi.unstubAllGlobals());

it("gives each new Assistant a mascot and color the others are not using", () => {
  const first = createAssistant();
  const second = createAssistant();
  expect(second.mascot).not.toBe(first.mascot);
  expect(second.color).not.toBe(first.color);
  expect(assistantLook(first).name).toMatch(/^Assistant[A-Z]/);
  expect(first.projects).toEqual([]);
});

it("adds each project once and takes one away by its path", () => {
  const { id } = createAssistant(["/code/app"]);
  addAssistantProject(id, "/code/site");
  addAssistantProject(id, "/code/app/");
  expect(findAssistant(id)?.projects).toEqual(["/code/app", "/code/site"]);
  expect(assistantWorksOn(findAssistant(id)!, "/code/site/")).toBe(true);
  removeAssistantProject(id, "/code/app/");
  expect(findAssistant(id)?.projects).toEqual(["/code/site"]);
});

it("keeps the rail's order and forgets a removed Assistant", () => {
  const a = createAssistant();
  const b = createAssistant();
  const c = createAssistant();
  reorderAssistants([c.id, a.id, b.id]);
  expect(listAssistants().map((assistant) => assistant.id)).toEqual([c.id, a.id, b.id]);
  removeAssistant(a.id);
  expect(listAssistants().map((assistant) => assistant.id)).toEqual([c.id, b.id]);
});

it("names its projects the way a sentence would", () => {
  const project = (name: string) => ({ path: `/code/${name}`, name });
  expect(assistantProjectsPhrase([])).toBe("");
  expect(assistantProjectsPhrase([project("app")])).toBe("app");
  expect(
    assistantProjectsPhrase([project("app"), project("site"), project("api")]),
  ).toBe("app, site and api");
});

it("forgets its background along with the Assistant", () => {
  const assistant = createAssistant();
  saveProjectChatBackgroundSettings(assistantBackgroundKey(assistant.id), {
    path: "/bg/assistant.png",
    emptyOpacity: 0.24,
    sessionOpacity: 0.24,
    scope: "all",
    effect: "gradient-blur",
  });
  expect(assistantChatBackground(assistant.id)?.path).toBe("/bg/assistant.png");
  removeAssistant(assistant.id);
  expect(assistantChatBackground(assistant.id)).toBeNull();
});
