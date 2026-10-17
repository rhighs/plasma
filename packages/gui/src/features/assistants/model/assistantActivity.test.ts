import { expect, it } from "vitest";
import type { Block } from "../../sessions/model/session";
import {
  resolveAssistantActivity,
  type AssistantActivitySelection,
} from "./assistantActivity";

const blocks: Block[] = [
  { id: "user", role: "user", text: "Inspect" },
  {
    id: "call",
    role: "tool",
    text: "Inspect file",
    tool: { status: "in_progress" },
  },
];
const selection: AssistantActivitySelection = {
  sessionId: "assistant",
  turnId: "user",
  blocks,
};

it("follows the selected live turn, including new steps and settled tool state", () => {
  const updated: Block[] = [
    blocks[0],
    { ...blocks[1], tool: { status: "completed" } },
    { id: "reply", role: "assistant", text: "Done" },
  ];
  expect(
    resolveAssistantActivity(selection, { id: "assistant", blocks: updated, busy: true }),
  ).toEqual({
    turnId: "user",
    blocks: updated,
    live: true,
  });
  expect(
    resolveAssistantActivity(selection, { id: "assistant", blocks: updated, busy: false })
      ?.live,
  ).toBe(false);
  expect(
    resolveAssistantActivity(selection, {
      id: "assistant",
      blocks: [
        ...updated,
        { id: "next", role: "user", text: "Another request" },
      ],
      busy: true,
    })?.live,
  ).toBe(false);
});

it("retains an archived turn without borrowing another turn or Assistant's activity", () => {
  expect(
    resolveAssistantActivity(selection, {
      id: "assistant",
      blocks: [{ id: "new", role: "user", text: "Latest" }],
      busy: true,
    }),
  ).toEqual({
    turnId: "user",
    blocks,
    live: false,
  });
  expect(
    resolveAssistantActivity(selection, { id: "another-assistant", blocks }),
  ).toBeNull();
  expect(resolveAssistantActivity(selection, undefined)).toBeNull();
  expect(resolveAssistantActivity(null, { id: "assistant", blocks })).toBeNull();
});

it("keeps completion activity separate from the previous reply before any output arrives", () => {
  const notification: Block = {
    id: "notification",
    role: "user",
    text: "Hidden completion prompt",
    internal: true,
    startedAt: 2_000,
    assistantSessionCompletion: {
      sessionId: "worker",
      title: "Review",
      status: "completed",
    },
  };
  const session = { id: "assistant", blocks: [...blocks, notification], busy: true };
  expect(resolveAssistantActivity(selection, session)?.live).toBe(false);
  const completionSelection = {
    sessionId: "assistant",
    turnId: notification.id,
    blocks: [notification],
  };
  const step: Block = {
    id: "check-report",
    role: "tool",
    text: "Read the review session",
    tool: { status: "in_progress" },
  };
  const updated = { ...session, blocks: [...session.blocks, step] };
  expect(resolveAssistantActivity(completionSelection, updated)).toEqual({
    turnId: notification.id,
    blocks: [notification, step],
    live: true,
  });
});
