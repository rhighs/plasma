import type { ApprovalDecision } from "../../../integrations/harness";
import type { Attachment, Session } from "../../sessions/model/session";
import type { UserQuestionReply } from "../../sessions/model/userQuestion";
import { displayAttachments } from "../../sessions/model/attachments";
import { listAssistants, assistantLook, assistantState, type AssistantStatus } from "./assistant";
import { pixelLayers } from "../../projects/model/pixelMascots";

export const FLOATING_ASSISTANT_CHANGED = "assistant_chat_changed";
export const FLOATING_ASSISTANT_REQUEST = "assistant_chat_request";
export type FloatingAssistantEntry = {
  id: string;
  name: string;
  mascot: string;
  color: string;
  sessionId: string | null;
  status: AssistantStatus;
};
export type FloatingAssistantView = {
  assistants: FloatingAssistantEntry[];
  assistantId: string | null;
  session: Session | null;
  error: string | null;
};
export type FloatingAssistantAction =
  | { kind: "open" }
  | { kind: "submit"; text: string; attachments: Attachment[] }
  | { kind: "stop" }
  | { kind: "create" }
  | { kind: "approval"; requestId: number; decision: ApprovalDecision }
  | { kind: "question"; requestId: number; reply: UserQuestionReply }
  | { kind: "questionInteraction"; requestId: number }
  | { kind: "reveal" }
  | { kind: "openFile"; path: string }
  | { kind: "openArtifact"; id: string }
  | { kind: "resume" };
export type FloatingAssistantRequest = {
  id: number;
  assistantId: string;
  action: FloatingAssistantAction;
};

export function floatingAssistantRoster(
  enabled: boolean,
  sessions: readonly Session[] = [],
): FloatingAssistantEntry[] {
  return enabled
    ? listAssistants().map((assistant) => {
        const session = sessions.find((s) => s.id === assistant.sessionId);
        return {
          id: assistant.id,
          ...assistantLook(assistant),
          sessionId: assistant.sessionId ?? null,
          status: session ? assistantState(session).status : "idle",
        };
      })
    : [];
}

/** Draw the same portraits in AppKit without a second set of mascot assets. */
export function floatingAssistantMenuMascots(assistants: FloatingAssistantEntry[]) {
  return assistants.map((assistant) => {
    const { body, open } = pixelLayers(assistant.mascot, assistant.color);
    return { assistantId: assistant.id, rects: [...body, ...open] };
  });
}

/** Blob URLs belong to their webview; send attachment bytes/paths instead. */
export function floatingAssistantSession(session: Session): Session {
  return {
    ...session,
    blocks: session.blocks.map((block) =>
      block.attachments?.length
        ? { ...block, attachments: floatingAssistantAttachments(block.attachments) }
        : block,
    ),
    queuedMessages: session.queuedMessages?.map((message) => ({
      ...message,
      attachments: floatingAssistantAttachments(message.attachments),
    })),
  };
}

export function floatingAssistantAttachments(
  attachments: Attachment[],
): Attachment[] {
  return displayAttachments(attachments).map(
    ({ previewUrl: _preview, ...file }) => file,
  );
}

export type FloatingAssistantHost = {
  open(assistantId: string): Promise<Session | undefined>;
  submit(
    sessionId: string,
    text: string,
    attachments: Attachment[],
  ): boolean | void;
  stop(sessionId: string): void;
  approval(
    sessionId: string,
    requestId: number,
    decision: ApprovalDecision,
  ): void;
  question(
    sessionId: string,
    requestId: number,
    reply: UserQuestionReply,
  ): void;
  questionInteraction(sessionId: string, requestId: number): void;
  reveal(assistantId: string): Promise<void>;
  openFile(path: string): void | Promise<void>;
  openArtifact?(assistantId: string, id: string): void | Promise<void>;
  resume(sessionId: string): void;
  /** Add an Assistant and show it in place of the chat that asked. */
  create?(fromAssistantId: string): Promise<void>;
};

/** Preparation may await disk; recheck the receipt before mutating a session. */
export async function deliverFloatingAssistantRequest(
  request: FloatingAssistantRequest,
  host: FloatingAssistantHost,
  accept: () => Promise<boolean>,
): Promise<Session | undefined> {
  const session = await host.open(request.assistantId);
  if (!session) throw new Error("That Assistant is no longer available.");
  if (!(await accept())) return undefined;
  const action = request.action;
  switch (action.kind) {
    case "open":
      break;
    case "submit":
      if (host.submit(session.id, action.text, action.attachments) === false)
        throw new Error(
          "The message could not be sent. Try again in a moment.",
        );
      break;
    case "stop":
      host.stop(session.id);
      break;
    case "approval":
      host.approval(session.id, action.requestId, action.decision);
      break;
    case "question":
      host.question(session.id, action.requestId, action.reply);
      break;
    case "questionInteraction":
      host.questionInteraction(session.id, action.requestId);
      break;
    case "reveal":
      await host.reveal(request.assistantId);
      break;
    case "openFile":
      await host.openFile(action.path);
      break;
    case "openArtifact":
      if (!host.openArtifact) throw new Error("Artifacts are unavailable.");
      await host.openArtifact(request.assistantId, action.id);
      break;
    case "resume":
      host.resume(session.id);
      break;
    case "create":
      if (!host.create) throw new Error("New Assistants are unavailable here.");
      await host.create(request.assistantId);
      break;
    default:
      throw new Error("Unknown chat action.");
  }
  return session;
}
