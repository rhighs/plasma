import type { HarnessInteractionState, HarnessLifecycle, HarnessTranscript, SupercodeClient } from "@supercode/client"
import { createMemo, createResource, createSignal, For, onCleanup, Show } from "solid-js"
import { useClient } from "../../context/client"
import { useTheme } from "../../context/theme"
import { errorMessage } from "../../util/error"
import { DialogPrompt } from "../../ui/dialog-prompt"
import { useDialog } from "../../ui/dialog"
import { useToast } from "../../ui/toast"
import { reconcileHarness } from "./harness-reconcile"
import { HarnessStatus, harnessPresentation } from "./harness-status"

/** A running harness accepts a text steer; ready and settled sessions admit a new run. */
export function submitHarnessText(input: {
  readonly api: Pick<SupercodeClient["harness"], "run" | "steer">
  readonly sessionID: string
  readonly lifecycle: HarnessLifecycle
  readonly text: string
  readonly id?: string
  readonly action?: "run" | "steer"
}) {
  const action = input.action ?? (input.lifecycle === "running" ? "steer" : "run")
  if (action === "run") return input.api.run({ sessionID: input.sessionID, id: input.id, text: input.text })
  return input.api.steer({ sessionID: input.sessionID, id: input.id, text: input.text }).then((result) => {
    if (result.accepted) return result
    throw new Error("The harness run changed before the steer was delivered. Refresh and try again.")
  })
}

export type HarnessSubmission = {
  readonly action: "run" | "steer"
  readonly id: string
  readonly text: string
}

export function prepareHarnessSubmission(input: {
  readonly pending?: HarnessSubmission
  readonly lifecycle: HarnessLifecycle
  readonly activeRunID?: string
  readonly text: string
  readonly createRunID?: () => string
}): HarnessSubmission {
  if (input.pending?.text === input.text) return input.pending
  if (input.lifecycle === "running") {
    if (!input.activeRunID) throw new Error("The active harness run is unavailable. Refresh and try again.")
    return { action: "steer", id: input.activeRunID, text: input.text }
  }
  return {
    action: "run",
    id: input.createRunID?.() ?? `hrun_${crypto.randomUUID().replaceAll("-", "")}`,
    text: input.text,
  }
}

/**
 * One reconciliation reads a complete durable projection. Queue at most one
 * trailing read while streamed events arrive so they cannot fan out into
 * parallel full-transcript requests.
 */
export function createHarnessRefreshQueue(refresh: () => Promise<unknown>) {
  let pending = false
  let running: Promise<void> | undefined

  const run = () => {
    pending = true
    if (running) return running
    running = (async () => {
      try {
        while (pending) {
          pending = false
          await refresh()
        }
      } finally {
        running = undefined
        if (pending) void run().catch(() => undefined)
      }
    })()
    return running
  }

  return run
}

/**
 * The reference TUI's server-backed harness surface. It has no process or
 * provider state of its own: every display and mutation starts from the typed
 * snapshot returned by the server.
 */
export function HarnessSurface(props: { sessionID: string }) {
  const client = useClient()
  const theme = useTheme()
  const toast = useToast()
  const dialog = useDialog()
  const [detail, { refetch }] = createResource(
    () => props.sessionID,
    (sessionID) => reconcileHarness(client.api.harness, sessionID),
  )
  const [mutating, setMutating] = createSignal(false)
  const [pendingSubmission, setPendingSubmission] = createSignal<HarnessSubmission>()
  const refresh = createHarnessRefreshQueue(() => Promise.resolve(refetch()))
  onCleanup(
    client.event.listen((message) => {
      const event = message.details
      if (
        !event.type.startsWith("harness.") ||
        !("sessionID" in event.data) ||
        event.data.sessionID !== props.sessionID
      )
        return
      void refresh().catch(() => undefined)
    }),
  )
  onCleanup(client.event.on("server.connected", () => void refresh().catch(() => undefined)))
  const snapshot = createMemo(() => {
    const value = detail()
    if (!value) return
    if (detail.error) return { ...value.snapshot, freshness: "replay-failed" as const }
    if (detail.loading) return { ...value.snapshot, freshness: "stale-reconciling" as const }
    return value.snapshot
  })
  const presentation = createMemo(() => {
    const value = detail()
    const current = snapshot()
    return value && current ? harnessPresentation(current, value.capability) : undefined
  })
  const pendingInteractions = createMemo(
    () => detail()?.snapshot.interactions.filter((item) => item.status === "pending") ?? [],
  )

  const mutate = async (action: () => Promise<unknown>) => {
    if (mutating()) return false
    setMutating(true)
    try {
      await action()
      await refresh()
      return true
    } catch (error) {
      toast.show({ title: "Harness action failed", message: errorMessage(error), variant: "error" })
      return false
    } finally {
      setMutating(false)
    }
  }
  const openRun = () =>
    dialog.replace(() => (
      <DialogPrompt
        title="Start harness run"
        placeholder="Describe the work"
        busy={mutating()}
        onConfirm={(text) => {
          if (!text.trim()) return
          const current = detail()
          if (!current) return
          let submission: HarnessSubmission
          try {
            submission = prepareHarnessSubmission({
              pending: pendingSubmission(),
              lifecycle: current.snapshot.lifecycle,
              activeRunID: current.snapshot.run?.id,
              text,
            })
          } catch (error) {
            toast.show({ title: "Harness action failed", message: errorMessage(error), variant: "error" })
            return
          }
          setPendingSubmission(submission)
          void mutate(() =>
            submitHarnessText({
              api: client.api.harness,
              sessionID: props.sessionID,
              lifecycle: current.snapshot.lifecycle,
              id: submission.id,
              action: submission.action,
              text: submission.text,
            }),
          ).then((accepted) => {
            if (!accepted) return
            setPendingSubmission()
            dialog.clear()
          })
        }}
        onCancel={() => {
          setPendingSubmission()
          dialog.clear()
        }}
      />
    ))
  const openQuestion = (interaction: HarnessInteractionState) =>
    dialog.replace(() => (
      <DialogPrompt
        title="Answer harness question"
        description={() => <text fg={theme.text.muted}>{interaction.prompt}</text>}
        placeholder="Enter a response"
        busy={mutating()}
        onConfirm={(answer) => {
          if (!answer.trim()) return
          void mutate(() =>
            client.api.harness.interaction.respond({
              sessionID: props.sessionID,
              interactionID: interaction.id,
              outcome: "accepted",
              answer,
            }),
          ).then((accepted) => {
            if (accepted) dialog.clear()
          })
        }}
        onCancel={() => dialog.clear()}
      />
    ))

  return (
    <box flexShrink={0} flexDirection="column" marginBottom={1}>
      <Show when={detail.loading}>
        <text fg={theme.text.muted}>Harness · syncing server state</text>
      </Show>
      <Show when={detail.error}>
        <box flexDirection="row" gap={1}>
          <text wrapMode="none" truncate flexGrow={1} minWidth={0} fg={theme.text.feedback.error.base}>
            Could not load harness status: {errorMessage(detail.error)}
          </text>
          <text fg={theme.text.action.secondary.base} onMouseUp={() => void refetch()}>
            retry
          </text>
        </box>
      </Show>
      <Show when={detail()}>
        {(value) => (
          <>
            <HarnessStatus
              snapshot={snapshot() ?? value().snapshot}
              capability={value().capability}
              onControl={{
                interrupt: () => mutate(() => client.api.harness.interrupt({ sessionID: props.sessionID })),
                recover: () => mutate(() => client.api.harness.recover({ sessionID: props.sessionID })),
                submit: openRun,
                newRun: openRun,
              }}
            />
            <For each={pendingInteractions()}>
              {(interaction) => (
                <HarnessInteraction
                  interaction={interaction}
                  enabled={presentation()?.controls.respond === true && !mutating()}
                  onRespond={(outcome) =>
                    mutate(() =>
                      client.api.harness.interaction.respond({
                        sessionID: props.sessionID,
                        interactionID: interaction.id,
                        outcome,
                      }),
                    )
                  }
                  onOpenQuestion={() => openQuestion(interaction)}
                />
              )}
            </For>
            <Show when={value().snapshot.transcript.length > 0}>
              <HarnessTranscript entries={value().snapshot.transcript} />
            </Show>
            <Show when={value().snapshot.work.some((item) => item.status === "running")}>
              <text fg={theme.text.muted}>
                {`${value().snapshot.work.filter((item) => item.status === "running").length} provider worker${
                  value().snapshot.work.filter((item) => item.status === "running").length === 1 ? "" : "s"
                } active`}
              </text>
            </Show>
          </>
        )}
      </Show>
    </box>
  )
}

function HarnessTranscript(props: { entries: readonly HarnessTranscript[] }) {
  const theme = useTheme()

  return (
    <box flexDirection="column" marginBottom={1}>
      <text fg={theme.text.muted}>Harness transcript</text>
      <For each={props.entries}>
        {(entry) => (
          <box flexDirection="column">
            <text fg={theme.text.muted}>{entry.kind}</text>
            <text wrapMode="word" fg={theme.text.base}>
              {entry.text}
            </text>
          </box>
        )}
      </For>
    </box>
  )
}

function HarnessInteraction(props: {
  interaction: HarnessInteractionState
  enabled: boolean
  onRespond: (outcome: "accepted" | "declined") => void
  onOpenQuestion: () => void
}) {
  const theme = useTheme()
  const label = () => (props.interaction.kind === "question" ? "Question needs a text response" : "Approval requested")

  return (
    <box flexDirection="column" marginBottom={1}>
      <text fg={theme.text.feedback.warning.base}>{label()}</text>
      <text wrapMode="word" fg={theme.text.muted}>
        {props.interaction.prompt}
      </text>
      <Show
        when={props.interaction.kind === "question"}
        fallback={
          <box height={1} flexDirection="row" gap={1}>
            <text
              fg={props.enabled ? theme.text.action.primary.base : theme.text.muted}
              onMouseUp={() => props.enabled && props.onRespond("accepted")}
            >
              accept
            </text>
            <text
              fg={props.enabled ? theme.text.action.destructive.base : theme.text.muted}
              onMouseUp={() => props.enabled && props.onRespond("declined")}
            >
              decline
            </text>
          </box>
        }
      >
        <text
          fg={props.enabled ? theme.text.action.primary.base : theme.text.muted}
          onMouseUp={() => props.enabled && props.onOpenQuestion()}
        >
          answer
        </text>
      </Show>
    </box>
  )
}
