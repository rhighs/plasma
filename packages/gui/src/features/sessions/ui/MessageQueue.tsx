import { useEffect, useRef, useState } from "react";
import {
  Check,
  ChevronDown,
  ChevronUp,
  CornerDownRight,
  ListEnd,
  Pause,
  Pencil,
  Play,
  Trash2,
  X,
} from "../../../shared/ui/icons";
import { isImeComposition } from "../../../shared/lib/keyboard";
import { canMoveQueuedMessage } from "../model/messageQueue";
import type {
  Attachment,
  MessageQueueStatus,
  QueuedMessage,
} from "../model/session";
import { AttachmentChip } from "./AttachmentChip";

export function MessageQueue({
  messages,
  status,
  onDelete,
  onEdit,
  onMove,
  onEditingChange,
  onSteer,
  onResume,
  variant = "queue",
  sendingId,
}: {
  messages: QueuedMessage[];
  status?: MessageQueueStatus;
  onDelete?: (messageId: string) => void;
  onEdit?: (
    messageId: string,
    text: string,
    attachments: Attachment[],
  ) => void;
  onMove?: (messageId: string, direction: -1 | 1) => void;
  onEditingChange?: (messageId?: string) => void;
  onSteer?: (messageId: string) => void;
  onResume?: () => void;
  variant?: "queue" | "messages";
  sendingId?: string;
}) {
  const [editingId, setEditingId] = useState<string>();
  const [editDraft, setEditDraft] = useState("");
  const [editAttachments, setEditAttachments] = useState<Attachment[]>([]);
  const onEditingChangeRef = useRef(onEditingChange);
  onEditingChangeRef.current = onEditingChange;
  const editingIdRef = useRef(editingId);
  editingIdRef.current = editingId;
  useEffect(() => {
    return () => {
      if (editingIdRef.current) onEditingChangeRef.current?.();
    };
  }, []);
  if (messages.length === 0) return null;
  const paused = status === "paused";
  const failed = messages.some((message) => message.error);

  const startEdit = (message: QueuedMessage) => {
    setEditingId(message.id);
    setEditDraft(message.text);
    setEditAttachments(message.attachments);
    onEditingChange?.(message.id);
  };
  const cancelEdit = () => {
    setEditingId(undefined);
    setEditDraft("");
    setEditAttachments([]);
    onEditingChange?.();
  };
  const saveEdit = (message: QueuedMessage) => {
    if (!editDraft.trim() && editAttachments.length === 0) return;
    onEdit?.(message.id, editDraft, editAttachments);
    setEditingId(undefined);
    setEditDraft("");
    setEditAttachments([]);
  };

  return (
    <div className="px-2 text-content/55" data-message-queue>
      <div
        className="relative z-0 rounded-t-[10px] border border-b-0 border-content/10 bg-content/3 px-2 py-1"
        data-message-queue-card
      >
        {paused ? (
          <div className="flex h-7 items-center gap-2 border-b border-stroke text-[12px]">
            <Pause className="size-3.5" />
            <span className="min-w-0 flex-1 truncate">
              {failed
                ? "A message couldn't be sent"
                : variant === "messages"
                  ? "Messages paused"
                  : "Queue paused because you interrupted"}
            </span>
            <button
              type="button"
              onClick={onResume}
              className="flex h-6 shrink-0 items-center gap-1.5 rounded-md px-1.5 hover:bg-content/10 hover:text-content"
            >
              <Play className="size-3.5" />
              {failed ? "Retry" : "Resume"}
            </button>
          </div>
        ) : null}
        {variant === "messages" && !paused ? (
          <div role="status" className="py-1 text-[11px] text-content/50">
            {sendingId ? "Sending…" : "Waiting to send"}
          </div>
        ) : null}
        {messages.map((message, index) => {
          const sending = sendingId === message.id;
          const editing = editingId === message.id;
          const label =
            (message.assistantSessionCompletion
              ? message.assistantSessionCompletion.sessionCount
                ? `${message.assistantSessionCompletion.sessionCount} sessions finished`
                : `Session ${message.assistantSessionCompletion.status}: ${message.assistantSessionCompletion.title}`
              : message.text.trim()) ||
            message.noteCard?.title ||
            message.handoffCard?.brief ||
            `${message.attachments.length} attachment${message.attachments.length === 1 ? "" : "s"}`;
          return (
            <div
              key={message.id}
              className={`flex min-h-7 items-center gap-2 text-[12px] ${
                index > 0 ? "border-t border-stroke" : ""
              }`}
            >
              <ListEnd className="size-3.5 shrink-0" />
              {editing ? (
                <>
                  <textarea
                    autoFocus
                    aria-label="Edit queued message"
                    value={editDraft}
                    rows={1}
                    onChange={(event) => setEditDraft(event.target.value)}
                    onKeyDown={(event) => {
                      if (isImeComposition(event.nativeEvent)) return;
                      if (event.key === "Escape") {
                        event.preventDefault();
                        cancelEdit();
                      } else if (event.key === "Enter" && !event.shiftKey) {
                        event.preventDefault();
                        saveEdit(message);
                      }
                    }}
                    className="min-h-6 min-w-0 flex-1 resize-none rounded-md border border-content/15 bg-content/5 px-1.5 py-0.5 text-[12px] text-content outline-none focus:border-content/30"
                  />
                  {editAttachments.length ? (
                    <div className="flex min-w-0 flex-wrap gap-1 py-1">
                      {editAttachments.map((attachment) => (
                        <AttachmentChip
                          key={attachment.id}
                          attachment={attachment}
                          onRemove={() =>
                            setEditAttachments((current) =>
                              current.filter(
                                (entry) => entry.id !== attachment.id,
                              ),
                            )
                          }
                        />
                      ))}
                    </div>
                  ) : null}
                  <button
                    type="button"
                    title="Save queued message"
                    aria-label="Save queued message"
                    disabled={
                      !editDraft.trim() && editAttachments.length === 0
                    }
                    onClick={() => saveEdit(message)}
                    className="grid size-6 shrink-0 place-items-center rounded-md hover:bg-content/10 hover:text-content disabled:opacity-30"
                  >
                    <Check className="size-3.5" />
                  </button>
                  <button
                    type="button"
                    title="Cancel queued message edit"
                    aria-label="Cancel queued message edit"
                    onClick={cancelEdit}
                    className="grid size-6 shrink-0 place-items-center rounded-md hover:bg-content/10 hover:text-content"
                  >
                    <X className="size-3.5" />
                  </button>
                </>
              ) : (
                <>
                  <div className="min-w-0 flex-1 py-1">
                    <div className="truncate text-content/80" title={label}>
                      {label}
                    </div>
                    {message.error ? (
                      <p role="alert" className="text-red-400">
                        {message.error}
                      </p>
                    ) : null}
                  </div>
                  {onSteer && !message.assistantSessionCompletion ? (
                    <button
                      type="button"
                      disabled={sending}
                      onClick={() => onSteer?.(message.id)}
                      className="flex h-6 shrink-0 items-center gap-1.5 rounded-md px-1.5 hover:bg-content/10 hover:text-content"
                    >
                      <CornerDownRight className="size-3.5" />
                      Steer
                    </button>
                  ) : null}
                  {onMove ? (
                    <>
                      <button
                        type="button"
                        title="Move queued message earlier"
                        aria-label="Move queued message earlier"
                        disabled={
                          !canMoveQueuedMessage(
                            messages,
                            message.id,
                            -1,
                            sendingId,
                          )
                        }
                        onClick={() => onMove(message.id, -1)}
                        className="grid size-6 shrink-0 place-items-center rounded-md hover:bg-content/10 hover:text-content disabled:opacity-30"
                      >
                        <ChevronUp className="size-3.5" />
                      </button>
                      <button
                        type="button"
                        title="Move queued message later"
                        aria-label="Move queued message later"
                        disabled={
                          !canMoveQueuedMessage(
                            messages,
                            message.id,
                            1,
                            sendingId,
                          )
                        }
                        onClick={() => onMove(message.id, 1)}
                        className="grid size-6 shrink-0 place-items-center rounded-md hover:bg-content/10 hover:text-content disabled:opacity-30"
                      >
                        <ChevronDown className="size-3.5" />
                      </button>
                    </>
                  ) : null}
                  <button
                    type="button"
                    title="Edit queued message"
                    aria-label="Edit queued message"
                    disabled={sending || !!message.assistantSessionCompletion}
                    onClick={() => startEdit(message)}
                    className="grid size-6 shrink-0 place-items-center rounded-md hover:bg-content/10 hover:text-content"
                  >
                    <Pencil className="size-3.5" />
                  </button>
                  <button
                    type="button"
                    title="Remove queued message"
                    aria-label="Remove queued message"
                    disabled={sending}
                    onClick={() => onDelete?.(message.id)}
                    className="grid size-6 shrink-0 place-items-center rounded-md hover:bg-content/10 hover:text-content"
                  >
                    <Trash2 className="size-3.5" />
                  </button>
                </>
              )}
            </div>
          );
        })}
      </div>
    </div>
  );
}
