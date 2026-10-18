import { Text, View } from "react-native"
import type { RemoteFrame } from "@supercode/schema/remote-frame"
import type { RemoteMachine } from "@supercode/schema/remote-machine"
import { Button, EmptyState, ErrorState, LoadingState, Note, Row, Screen } from "../components/index.js"
import { entriesOf, relativeTime, sessionTitle, useMachineSessions, useMachines } from "../data/index.js"
import { useRemote } from "../remote/index.js"
import { useTheme } from "../theme/index.js"

/**
 * File-change review for a session, and the honest states of asking for it.
 *
 * The research is binding here and it is about the reader, not the pixels: on a
 * phone this is a review-and-steer surface rather than a file reader, so deep
 * reading stays a wide-screen activity and the phone's job is a changed-file
 * summary, per-file jumps, wrapped lines, a comment that sends review context
 * back to the agent, and one tap on a line to steer. The reference's diff
 * surface follows the same division — its phone-sized rules are the ones worth
 * taking — while its file tree, its sash-dragged split and its fold and syntax
 * machinery are desktop furniture.
 *
 * What this screen must never do is collapse its states. "No changes were
 * made", "the account refuses content from this machine", "the machine is not
 * connected", "the connector does not serve diffs yet" and "this session is not
 * in the index" are five different facts, and a phone user reading the wrong
 * one would act on the wrong one. Until the connector serves `session.diff`,
 * every one of them is reachable and none of them is "an empty diff".
 */

/**
 * The reference announces a file limit for very large changes (GitHub raised
 * its own from 300 to 1000 and said so). State the cap rather than silently
 * dropping files past it, and state it before the cap is hit.
 */
export const diffFileCap = 1000

/** The range this screen reads, in words. The control plane's `session.diff` reads turns, not commits. */
export function diffRangeLabel(session: RemoteFrame.Session, now: number = Date.now()): string {
  if (session.status === "running") return "This session's current turn, which is still running"
  return `This session's last turn · last activity ${relativeTime(session.last_activity_at, now)}`
}

export type DiffState = "unknown-session" | "revoked" | "policy" | "offline" | "unsupported"

export interface DiffStateStatement {
  readonly state: DiffState
  readonly title: string
  readonly body: string
}

/**
 * Why no patch can be read, in precedence order.
 *
 * A missing session outranks everything: there is nothing to review. A revoked
 * machine cannot be asked at all. The account's metadata-only policy outranks a
 * disconnected machine, because flipping the policy is a decision rather than a
 * wait — pointing someone at a reconnect for a refusal they set themselves
 * would be wrong. Offline outranks the connector gap only when it is the live
 * obstacle; a machine that is absent cannot tell us what it serves.
 */
export function diffState(input: {
  readonly sessionFound: boolean
  readonly machineStatus?: RemoteMachine.Status
  readonly metadataOnly: boolean
}): DiffStateStatement {
  if (!input.sessionFound)
    return {
      state: "unknown-session",
      title: "This session is not in the index",
      body: "The machine has not reported it. A session that was deleted, or a machine that has not published a snapshot since it was paired, looks like this — it is not a session with no changes.",
    }
  if (input.machineStatus === "revoked")
    return {
      state: "revoked",
      title: "This machine is no longer paired",
      body: "Its key was revoked, so this account cannot ask it for anything. Pair the machine again to review its work.",
    }
  if (input.metadataOnly)
    return {
      state: "policy",
      title: "Content is refused by policy on this machine",
      body: "This account set the machine to metadata only, so the control plane refuses content-bearing methods — diffs, transcripts and prompts stay on the machine. Sessions, statuses and interrupts are still relayed. This is a policy you can turn off, not a fault.",
    }
  if (input.machineStatus !== "online")
    return {
      state: "offline",
      title: "This machine is offline",
      body: "A diff is read from the machine that made the change, so there is nothing to show while it is away. Nothing is lost; the session's turn range is fixed and will be here when it reconnects.",
    }
  return {
    state: "unsupported",
    title: "This machine does not serve diffs yet",
    body: "Review needs the machine's connector to accept the `session.diff` relay method, which it does not do yet. The range this view reports is already fixed — the session's last turn — so what is missing is only the machine's half.",
  }
}

export interface DiffScreenProps {
  readonly machineID: string
  readonly sessionID: string
  readonly onBack?: () => void
}

export function DiffScreen(props: DiffScreenProps) {
  const theme = useTheme()
  const remote = useRemote()
  const lists = useMachineSessions()
  const machines = useMachines()

  const header = (
    <Row>
      <Text style={{ color: theme.text.muted, fontSize: theme.type.size.sm }}>
        {props.machineID} · {props.sessionID}
      </Text>
      {props.onBack === undefined ? null : <Button label="Back to session" tone="quiet" onPress={props.onBack} />}
    </Row>
  )

  if (lists.status === "loading" && lists.data === undefined) {
    return (
      <Screen title="Changes" header={header}>
        <LoadingState label="Reading the session index…" />
      </Screen>
    )
  }
  if (lists.status === "error" && lists.data === undefined) {
    return (
      <Screen title="Changes" header={header}>
        <ErrorState message={lists.error ?? "The control plane could not be reached"} onRetry={lists.reload} />
      </Screen>
    )
  }

  const entry = entriesOf(lists.data ?? []).find(
    (candidate) => candidate.machineID === props.machineID && candidate.session.session_id === props.sessionID,
  )
  const machine = (machines.data ?? []).find((candidate) => candidate.id === props.machineID)
  const statement = diffState({
    sessionFound: entry !== undefined,
    machineStatus:
      entry === undefined ? undefined : (remote.presence[props.machineID] ?? machine?.status ?? entry.machineStatus),
    // The index's policy flag is the account's own setting; live presence does
    // not change it, so the machine record is the right source.
    metadataOnly: machine?.metadata_only === true,
  })

  if (statement.state === "unknown-session") {
    return (
      <Screen title="Changes" header={header}>
        <EmptyState title={statement.title} body={statement.body} />
      </Screen>
    )
  }

  const session = entry?.session
  return (
    <Screen title="Changes" subtitle={session === undefined ? undefined : sessionTitle(session)} header={header}>
      <View style={{ gap: theme.space.md, padding: theme.space.lg }}>
        <Text style={{ color: theme.text.secondary, fontSize: theme.type.size.md }}>
          {session === undefined ? "" : diffRangeLabel(session)}
        </Text>
        <Note
          tone={statement.state === "policy" || statement.state === "revoked" ? "info" : "warning"}
          title={statement.title}
        >
          {statement.body}
        </Note>
        <ReviewRules />
      </View>
    </Screen>
  )
}

/**
 * What the review surface does when the patch arrives, stated now rather than
 * discovered later: the range, the wrap rule, the cap, and how a comment gets
 * back to the agent. It is the same list the reference's review strip implies.
 */
function ReviewRules() {
  const theme = useTheme()
  const rules = [
    `Unified, one column, long lines wrapped on request — Split is not offered on a phone, where deep reading is not the job.`,
    `A changed-file summary with +N/−M, and a jump per file. Counts are implementation changes by default, with the total in brackets.`,
    `A binary file is listed with its counts and no lines; a file past ${diffFileCap} files is named but not patched, and the cap is stated in the header before it is hit.`,
    `Tapping a line starts a comment, and comments are sent with the next message to the agent rather than filed on a hosting service.`,
  ]
  return (
    <View
      style={{
        backgroundColor: theme.background.inset,
        borderColor: theme.border.subtle,
        borderRadius: theme.radius.md,
        borderWidth: 1,
        gap: theme.space.sm,
        padding: theme.space.md,
      }}
    >
      <Text
        style={{ color: theme.text.secondary, fontSize: theme.type.size.sm, fontWeight: theme.type.weight.semibold }}
      >
        How review works here
      </Text>
      {rules.map((rule) => (
        <Text
          key={rule}
          style={{
            color: theme.text.secondary,
            fontSize: theme.type.size.sm,
            lineHeight: theme.type.size.sm * theme.type.lineHeight.normal,
          }}
        >
          {rule}
        </Text>
      ))}
    </View>
  )
}
