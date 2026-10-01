import { Plugin } from "@supercode/plugin/tui"
import type { ScrollBoxRenderable } from "@opentui/core"
import { useKeyboard, useTerminalDimensions } from "@opentui/solid"
import { createMemo, createSignal, Show } from "solid-js"
import { Spinner } from "../../component/spinner"
import { useConfig } from "../../config"
import { unconfirmedCopy, useClipboard } from "../../context/clipboard"
import { Keymap } from "../../context/keymap"
import { useTheme, useThemes } from "../../context/theme"
import { usePlugin } from "../../plugin/context"
import { DialogFrame, useDialog } from "../../ui/dialog"
import { useToast } from "../../ui/toast"
import { getScrollAcceleration } from "../../util/scroll"
import { useClient } from "../../context/client"
import { useRoute } from "../../context/route"
import { openFork } from "../../routes/session/dialog-fork"

// session.generate exposes the session's tools but runs no tool loop, so a
// tool call would surface as an empty answer.
const instructions = [
  "The user is asking a quick side question about the conversation so far.",
  "Answer directly and concisely in markdown from what you already know.",
  "Do not call any tools and do not take any actions.",
].join(" ")

export default Plugin.define({
  id: "supercode.btw",
  setup(context) {
    const [pending, setPending] = createSignal(0)

    context.ui.slot({
      append: "prompt.footer.status",
      render: () => {
        const theme = useTheme()
        return (
          <Show when={pending() > 0}>
            <box flexShrink={0}>
              <Spinner color={theme.text.muted}>/btw</Spinner>
            </box>
          </Show>
        )
      },
    })

    context.ui.slot({
      append: "app",
      render() {
        const toast = useToast()
        const route = useRoute()
        // Dialogs render beside PluginProvider, so Answer cannot call usePlugin().
        const plugins = usePlugin()
        context.keymap.layer(() => ({
          mode: "global",
          commands: [
            {
              id: "session.aside",
              title: "Ask a side question",
              description: "One-shot answer from the session's context without adding to the conversation",
              group: "Session",
              palette: true,
              slash: { name: "btw", arguments: true },
              async run(input) {
                if (route.data.type !== "session") {
                  toast.show({ message: "Open a session first", variant: "warning" })
                  return
                }
                const sessionID = route.data.sessionID
                const question =
                  input?.trim() || (await context.ui.dialog.prompt({ title: "/btw", placeholder: "Ask anything" }))
                if (!question) return
                const current = route.data
                if (current.type !== "session" || current.sessionID !== sessionID) return
                // Capture the transcript boundary before generation; the parent can advance while /btw runs.
                const through = context.data.session.message.list(sessionID).at(-1)?.id ?? null
                setPending((count) => count + 1)
                await context.client.session
                  .generate({ sessionID, prompt: [instructions, question].join("\n\n") })
                  .then((result) => {
                    const current = route.data
                    if (current.type !== "session" || current.sessionID !== sessionID) return
                    context.ui.dialog.show(() => (
                      <Answer
                        sessionID={sessionID}
                        through={through}
                        question={question}
                        answer={result.text.trim()}
                        agent={result.agent}
                        model={result.model}
                        markdown={plugins.markdown}
                      />
                    ))
                    context.ui.dialog.set({ size: "large" })
                  })
                  .catch((cause: unknown) => toast.error(cause))
                  .finally(() => setPending((count) => count - 1))
              },
            },
          ],
        }))
        return null
      },
    })
  },
})

export function Answer(props: {
  sessionID: string
  through: string | null
  question: string
  answer: string
  agent: string
  model: { id: string; providerID: string; variant?: string }
  markdown: ReturnType<typeof usePlugin>["markdown"]
}) {
  const dialog = useDialog()
  const toast = useToast()
  const client = useClient()
  const route = useRoute()
  const clipboard = useClipboard()
  const theme = useTheme().surface("dialog")
  const overlay = useTheme()
  const themes = useThemes()
  const syntax = themes.currentSyntax
  const config = useConfig().data
  const dimensions = useTerminalDimensions()
  const maxHeight = createMemo(() => Math.max(3, Math.floor(dimensions().height * 0.6) - 7))
  const [copied, setCopied] = createSignal(false)
  const [forking, setForking] = createSignal(false)
  let scroll: ScrollBoxRenderable | undefined

  const copy = () => {
    void clipboard
      .write(props.answer)
      .then((result) => (result === "copied" ? setCopied(true) : toast.show(unconfirmedCopy)))
      .catch(toast.error)
  }
  const fork = async () => {
    if (forking()) return
    setForking(true)
    await client.api.session
      .fork({
        sessionID: props.sessionID,
        through: props.through,
        appended: { question: props.question, answer: props.answer, agent: props.agent, model: props.model },
      })
      .then((session) => openFork({ sessionID: session.id, route, dialog, toast }))
      .catch(toast.error)
      .finally(() => setForking(false))
  }

  Keymap.createLayer(() => ({
    mode: "modal",
    commands: [
      { bind: "c", title: "Copy answer", group: "Dialog", run: copy },
      { bind: "f", title: "Fork side answer", group: "Dialog", run: fork },
      { id: "btw_fork", title: "Fork side answer", group: "Dialog", run: fork },
    ],
  }))

  useKeyboard((event) => {
    if (!scroll) return
    if (event.name === "up" || event.name === "k") return scroll.scrollBy(-1)
    if (event.name === "down" || event.name === "j") return scroll.scrollBy(1)
    if (event.name === "pageup") return scroll.scrollBy(-maxHeight())
    if (event.name === "pagedown") return scroll.scrollBy(maxHeight())
    if (event.name === "home") return scroll.scrollTo(0)
    if (event.name === "end") return scroll.scrollTo(scroll.scrollHeight)
  })

  return (
    <DialogFrame
      title="/btw"
      footer={
        <box flexDirection="row" flexWrap="wrap">
          <text onMouseUp={copy}>
            <span style={{ fg: copied() ? theme.text.feedback.success.base : theme.text.base }}>
              {copied() ? "✓" : "c"}
            </span>
            <span style={{ fg: theme.text.muted }}>{copied() ? " copied" : " copy"}</span>
          </text>
          <text fg={theme.text.muted}>{" · "}</text>
          <text onMouseUp={() => void fork()}>
            <span style={{ fg: theme.text.base }}>f</span>
            <span style={{ fg: theme.text.muted }}>{forking() ? " forking…" : " fork"}</span>
          </text>
          <text fg={theme.text.muted}>{" · "}</text>
          <text>
            <span style={{ fg: theme.text.base }}>j/k ↑/↓</span>
            <span style={{ fg: theme.text.muted }}> scroll</span>
          </text>
          <text fg={theme.text.muted}>{" · "}</text>
          <text onMouseUp={() => dialog.clear()}>
            <span style={{ fg: theme.text.base }}>esc</span>
            <span style={{ fg: theme.text.muted }}> close</span>
          </text>
        </box>
      }
    >
      <scrollbox
        ref={(element: ScrollBoxRenderable) => (scroll = element)}
        maxHeight={maxHeight()}
        contentOptions={{ minHeight: 0 }}
        scrollbarOptions={{ visible: false }}
        scrollAcceleration={getScrollAcceleration(config)}
      >
        <box paddingTop={1} paddingBottom={1}>
          <text fg={theme.text.muted} wrapMode="word">
            {props.question}
          </text>
          <markdown
            syntaxStyle={syntax()}
            renderNode={props.markdown()}
            content={props.answer}
            conceal
            internalBlockMode="top-level"
            tableOptions={{ style: "grid", cellPaddingX: 1 }}
            fg={overlay.markdown.text}
            bg={themes.currentTokens().background.base}
          />
        </box>
      </scrollbox>
    </DialogFrame>
  )
}
