import { createMemo, createSignal, onCleanup, onMount } from "solid-js"
import { useClient } from "../../context/client"
import { useData } from "../../context/data"
import { DialogSelect, type DialogSelectOption } from "../../ui/dialog-select"
import { Locale } from "../../util/locale"
import { DialogMessage } from "./dialog-message"
import { useDialog } from "../../ui/dialog"
import { useToast } from "../../ui/toast"
import { Spinner } from "../../component/spinner"
import type { PromptInfo } from "../../prompt/history"

type Prompt = { id: string; text: string; created: number }

export function DialogTimeline(props: {
  sessionID: string
  onMove: (messageID: string) => void
  setPrompt?: (prompt: PromptInfo) => void
}) {
  const data = useData()
  const dialog = useDialog()
  const client = useClient()
  const toast = useToast()
  // The store only holds a recent window of the transcript; older prompts are listed from the server.
  const [older, setOlder] = createSignal<Prompt[]>([])
  const [loading, setLoading] = createSignal(false)

  onMount(() => {
    dialog.setSize("large")
    if (!data.session.message.more(props.sessionID)) return
    const controller = new AbortController()
    onCleanup(() => controller.abort())
    setLoading(true)
    void (async () => {
      let cursor: string | undefined
      do {
        const page = await client.api.message.list(
          { sessionID: props.sessionID, type: "user", limit: 200, ...(cursor ? { cursor } : { order: "desc" }) },
          { signal: controller.signal },
        )
        const prompts = page.data.flatMap((message) =>
          message.type === "user" ? [{ id: message.id, text: message.text, created: message.time.created }] : [],
        )
        setOlder((previous) => [...previous, ...prompts])
        cursor = page.cursor.next ?? undefined
      } while (cursor)
    })()
      .catch((error) => {
        if (!controller.signal.aborted) toast.error(error)
      })
      .finally(() => setLoading(false))
  })

  const options = createMemo((): DialogSelectOption<string>[] => {
    const loaded = data.session.message
      .list(props.sessionID)
      .flatMap((message) =>
        message.type === "user" ? [{ id: message.id, text: message.text, created: message.time.created }] : [],
      )
    const ids = new Set(loaded.map((prompt) => prompt.id))
    return older()
      .filter((prompt) => !ids.has(prompt.id))
      .toReversed()
      .concat(loaded)
      .map(
        (prompt): DialogSelectOption<string> => ({
          title: prompt.text.replace(/\n/g, " "),
          value: prompt.id,
          footer: Locale.time(prompt.created),
          onSelect: (dialog) => {
            dialog.replace(() => (
              <DialogMessage messageID={prompt.id} sessionID={props.sessionID} setPrompt={props.setPrompt} />
            ))
          },
        }),
      )
      .reverse()
  })

  return (
    <DialogSelect
      onMove={(option) => props.onMove(option.value)}
      title="Timeline"
      options={options()}
      footer={loading() ? <Spinner>Loading older prompts…</Spinner> : undefined}
    />
  )
}
