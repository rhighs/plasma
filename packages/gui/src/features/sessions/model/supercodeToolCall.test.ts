import { describe, expect, it } from "vitest";
import type { Block } from "./session";
import { supercodeToolCall, supercodeWorkSummary } from "./supercodeToolCall";

function shell(text: string): Block {
  return { id: text, role: "tool", text, tool: { kind: "shell" } };
}

describe("Supercode CLI tool calls", () => {
  it("recognizes app actions with absolute, quoted, or bare executables", () => {
    expect(
      supercodeToolCall(
        shell(
          "/repo/target/debug/Supercode.app/Contents/MacOS/supercode-gui app notes.list --json '{}'",
        ),
      )?.label,
    ).toBe("List notes");
    expect(
      supercodeToolCall(
        shell(
          "'/Applications/Supercode App/supercode-gui' app folders.move --input -",
        ),
      )?.label,
    ).toBe("Move a session");
    expect(
      supercodeToolCall(
        shell('"C:\\Program Files\\Supercode\\supercode-gui.exe" app notes.list'),
      )?.label,
    ).toBe("List notes");
    expect(supercodeToolCall(shell("supercode-gui app --help"))?.label).toBe(
      "View CLI commands",
    );
    expect(
      supercodeToolCall(shell("supercode-gui app sessions.read --json '{}'"))?.label,
    ).toBe("Read a session");
    expect(
      supercodeToolCall(shell("supercode-gui app sessions.send --json '{}'"))?.label,
    ).toBe("Continue a session");
    expect(
      supercodeToolCall(shell("supercode-gui app sessions.draft --json '{}'"))?.label,
    ).toBe("Save a draft");
    for (const [action, label] of [
      ["sessions.stop", "Stop a session"],
      ["sessions.archive", "Archive a session"],
      ["sessions.delete", "Delete a session"],
    ]) {
      expect(
        supercodeToolCall(shell(`supercode-gui app ${action} --json '{}'`))?.label,
      ).toBe(label);
    }
    expect(
      supercodeToolCall(shell("supercode-gui app notes.write --input -"))?.label,
    ).toBe("Write a note");
    expect(
      supercodeToolCall({
        id: "generic",
        role: "tool",
        text: "Run command:",
        tool: { kind: "other", title: "supercode-gui app sessions.start" },
      })?.label,
    ).toBe("Start a session");
    expect(
      supercodeToolCall({
        id: "codex-action",
        role: "tool",
        text: "List",
        tool: {
          kind: "execute",
          preview: { kind: "shell", title: "supercode-gui app notes.list" },
        },
      })?.label,
    ).toBe("List notes");
  });

  it("does not restyle unrelated commands or text mentioning the CLI", () => {
    expect(supercodeToolCall(shell("supercode app notes.list"))).toBeUndefined();
    expect(
      supercodeToolCall(shell("echo supercode-gui app notes.list")),
    ).toBeUndefined();
    expect(supercodeToolCall(shell("supercode control list"))).toBeUndefined();
    expect(
      supercodeToolCall({
        id: "prose",
        role: "assistant",
        text: "supercode-gui app notes.list",
      }),
    ).toBeUndefined();
  });

  it("does not compact compound shell commands or hide a longer shell preview", () => {
    for (const command of [
      "supercode-gui app notes.list && echo extra",
      "supercode-gui app notes.list; echo extra",
      "supercode-gui app notes.list | cat",
      "supercode-gui app notes.list\necho extra",
      "supercode-gui app notes.list --json \"$(echo extra)\"",
    ]) {
      expect(supercodeToolCall(shell(command))).toBeUndefined();
    }
    expect(
      supercodeToolCall({
        id: "short-title",
        role: "tool",
        text: "supercode-gui app notes.list",
        tool: {
          kind: "shell",
          title: "supercode-gui app notes.list",
          preview: {
            kind: "shell",
            title: "supercode-gui app notes.list && echo extra",
          },
        },
      }),
    ).toBeUndefined();
    expect(
      supercodeToolCall(
        shell("supercode-gui app sessions.send --json '{\"prompt\":\"a; b\"}'"),
      )?.command,
    ).toBe("supercode-gui app sessions.send --json '{\"prompt\":\"a; b\"}'");
  });

  it("names a group only when all its tool calls use Supercode", () => {
    const calls = [
      shell("supercode-gui app --help"),
      shell("supercode-gui app notes.list"),
    ];
    expect(supercodeWorkSummary(calls, true)).toBe("Using Supercode");
    expect(supercodeWorkSummary(calls, false)).toBe("Used Supercode");
    expect(
      supercodeWorkSummary([...calls, shell("git status")], true),
    ).toBeUndefined();
  });
});
