import type { SessionMessageInfo } from "@supercode/client"
import { createMemo, Show } from "solid-js"
import { LiveLine } from "../../component/progress/live-line"
import { pulseAt, seconds, useNow } from "../../component/progress/pulse"
import { outputTokens, retryActivity } from "../../component/progress/verb"
import { useConfig } from "../../config"
import { useData } from "../../context/data"
import { usePromptRef } from "../../context/prompt"
import { useTheme } from "../../context/theme"

export function turn(messages: readonly SessionMessageInfo[]) {
  const idx = messages.findLastIndex((msg) => msg.type === "user")
  const after = idx < 0 ? messages : messages.slice(idx + 1)
  const first = idx < 0 ? messages.find((msg) => msg.type === "assistant") : messages[idx]
  return {
    start: first?.time.created,
    tokens: outputTokens(after),
  }
}

export function SessionLiveLine(props: { sessionID: string }) {
  const data = useData()
  const theme = useTheme()
  const config = useConfig().data
  const prompt = usePromptRef()
  const busy = createMemo(() => data.session.status(props.sessionID) === "running")
  const retry = createMemo(() => {
    const last = data.session.message.list(props.sessionID).findLast((msg) => msg.type === "assistant")
    return last?.type === "assistant" ? last.retry : undefined
  })
  const retryNow = useNow(() => retry() !== undefined, 1_000)
  const retryText = createMemo(() => {
    const value = retry()
    return value ? retryActivity(value, retryNow()) : undefined
  })
  const animate = () => config.animations ?? true
  const now = useNow(() => busy() && animate())
  const cur = createMemo(() => turn(data.session.message.list(props.sessionID)))
  const elapsed = createMemo(() => {
    const start = cur().start
    return animate() && start !== undefined ? seconds(now() - start) : undefined
  })
  // The transcript renders the running step itself — the Thinking row, the running tool block, the
  // streaming text — so the live line repeats nothing a turn already shows; retry backoff is the
  // only status with no row above it.
  return (
    <Show when={busy() || retryText()}>
      <LiveLine
        theme={theme}
        pulse={pulseAt(now(), animate())}
        activity={retryText()}
        cost={data.session.cost(props.sessionID)}
        elapsed={elapsed()}
        tokens={cur().tokens}
        interrupting={prompt.interrupting()}
        animations={animate()}
      />
    </Show>
  )
}
