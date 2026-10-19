import type {
  SessionInfo,
  SessionMessageInfo,
  SessionNativeImportPreview,
  SessionNativeImportSource,
} from "@supercode/client"
import type { Block, Session } from "./session"

export type NativeHistoryApi = {
  preview(source: SessionNativeImportSource, content: string): Promise<SessionNativeImportPreview>
  import(
    source: SessionNativeImportSource,
    content: string,
    cwd: string,
  ): Promise<{ deduped: boolean; session: SessionInfo; messages: SessionMessageInfo[] }>
}

const SOURCES: SessionNativeImportSource[] = ["claude", "codex"]
const SOURCE_LABEL: Record<SessionNativeImportSource, string> = { claude: "Claude Code", codex: "Codex" }

export const nativeSourceLabel = (source: SessionNativeImportSource) => SOURCE_LABEL[source]

export async function previewNativeFile(
  api: Pick<NativeHistoryApi, "preview">,
  content: string,
): Promise<SessionNativeImportPreview> {
  const errs: string[] = []
  for (const source of SOURCES) {
    try {
      return await api.preview(source, content)
    } catch (err) {
      errs.push(err instanceof Error ? err.message : String(err))
    }
  }
  throw new Error(`Not a Claude Code or Codex transcript (${errs.join("; ")})`)
}

export function nativeCapabilityLines(preview: SessionNativeImportPreview): string[] {
  const label = SOURCE_LABEL[preview.source]
  return [
    "Imported as text history; the original stays untouched.",
    `${label} runtime state is not recreated, so the session cannot be resumed in ${label}.`,
    "Sending a message continues it as a Supercode conversation with this history as context.",
    ...(preview.omitted.tools > 0 || preview.omitted.attachments > 0
      ? [`Not imported: ${preview.omitted.tools} tool entries and ${preview.omitted.attachments} attachments.`]
      : []),
  ]
}

export function nativeImportedSession(
  seed: Session,
  imported: { session: SessionInfo; messages: SessionMessageInfo[] },
): Session {
  return {
    ...seed,
    providerSessionId: imported.session.id,
    title: imported.session.title ?? seed.title,
    blocks: imported.messages.flatMap((message): Block[] => {
      if (message.type === "user") {
        return [
          {
            id: message.id,
            role: "user",
            text: message.text,
            startedAt: message.time.created,
            providerTurnId: message.id,
          },
        ]
      }
      if (message.type !== "assistant") return []
      const text = message.content.flatMap((part) => (part.type === "text" ? [part.text] : [])).join("\n\n")
      return text ? [{ id: message.id, role: "assistant", text }] : []
    }),
  }
}
