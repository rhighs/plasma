import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import {
  clearProjectProviders,
  loadProjectProviderSettings,
  projectProvidersRevision,
  rebaseProjectProviders,
  setProjectDefaultModel,
  setProjectDefaultProvider,
  setProjectProviderHidden,
} from "./projectProviders";

describe("project provider settings", () => {
  let storage: Map<string, string>;

  beforeEach(() => {
    storage = new Map();
    vi.stubGlobal("localStorage", {
      getItem: (key: string) => storage.get(key) ?? null,
      setItem: (key: string, value: string) => {
        storage.set(key, value);
      },
    });
  });

  afterEach(() => {
    vi.unstubAllGlobals();
  });

  it("is empty by default and falls back to global", () => {
    expect(loadProjectProviderSettings("/repo/a")).toEqual({});
    expect(loadProjectProviderSettings(undefined)).toEqual({});
  });

  it("stores a project default provider and model", () => {
    setProjectDefaultProvider("/repo/a", "claude", "claude:opus-5");
    expect(loadProjectProviderSettings("/repo/a")).toEqual({
      defaultHarness: "claude",
      defaultModel: "claude:opus-5",
    });
  });

  it("stores per-provider models and hidden providers", () => {
    setProjectDefaultModel("/repo/a", "codex", "codex:gpt-5.6-luna");
    setProjectProviderHidden("/repo/a", "claude", true);
    setProjectProviderHidden("/repo/a", "codex", true);
    setProjectProviderHidden("/repo/a", "claude", false);
    expect(loadProjectProviderSettings("/repo/a")).toEqual({
      models: { codex: "codex:gpt-5.6-luna" },
      hidden: ["codex"],
    });
  });

  it("scopes settings to the project path", () => {
    setProjectProviderHidden("/repo/a", "claude", true);
    expect(loadProjectProviderSettings("/repo/b")).toEqual({});
  });

  it("treats trailing slashes as the same project", () => {
    setProjectProviderHidden("/repo/a/", "claude", true);
    expect(loadProjectProviderSettings("/repo/a").hidden).toEqual(["claude"]);
  });

  it("drops the project entry once nothing is overridden", () => {
    setProjectProviderHidden("/repo/a", "claude", true);
    setProjectProviderHidden("/repo/a", "claude", false);
    expect(storage.get("supercode.projectProviderSettings.v1")).toBe("{}");
  });

  it("clears and rebases project entries", () => {
    setProjectProviderHidden("/repo/a", "claude", true);
    clearProjectProviders("/repo/a");
    expect(loadProjectProviderSettings("/repo/a")).toEqual({});

    setProjectProviderHidden("/repo/a", "codex", true);
    rebaseProjectProviders("/repo/a", "/repo/renamed");
    expect(loadProjectProviderSettings("/repo/a")).toEqual({});
    expect(loadProjectProviderSettings("/repo/renamed").hidden).toEqual([
      "codex",
    ]);
  });

  it("drops provider ids this build no longer ships", () => {
    storage.set(
      "supercode.projectProviderSettings.v1",
      JSON.stringify({
        "/repo/a": {
          defaultHarness: "cursor",
          defaultModel: "claude:opus-5",
          models: { cursor: "cursor:composer-2.5", codex: "codex:gpt-5.6-luna" },
          hidden: ["grok", "claude"],
        },
      }),
    );
    expect(loadProjectProviderSettings("/repo/a")).toEqual({
      defaultModel: "claude:opus-5",
      models: { codex: "codex:gpt-5.6-luna" },
      hidden: ["claude"],
    });
  });

  it("ignores malformed storage", () => {
    storage.set("supercode.projectProviderSettings.v1", "{not json");
    expect(loadProjectProviderSettings("/repo/a")).toEqual({});
    storage.set("supercode.projectProviderSettings.v1", JSON.stringify([1, 2]));
    expect(loadProjectProviderSettings("/repo/a")).toEqual({});
  });

  it("bumps the revision on writes", () => {
    const before = projectProvidersRevision();
    setProjectProviderHidden("/repo/a", "claude", true);
    expect(projectProvidersRevision()).toBeGreaterThan(before);
  });
});
