import { TextAttributes } from "@opentui/core"
import type { SessionContextBreakdownCategory, SessionContextBreakdownInfo } from "@supercode/client"
import { createMemo, createResource, createSignal, Match, Switch } from "solid-js"
import { useTerminalDimensions } from "@opentui/solid"
import { useClient } from "../context/client"
import { useTheme } from "../context/theme"
import { type DialogContext, useDialog } from "../ui/dialog"
import { DialogSelect, type DialogSelectOption } from "../ui/dialog-select"
import { errorMessage } from "../util/error"
import { Locale } from "../util/locale"
import { sheetGutter } from "../ui/layout"

const LABELS: Record<SessionContextBreakdownCategory, string> = {
  system: "System prompt",
  instructions: "Instructions",
  skills: "Skills",
  conversation: "Conversation",
  tool_results: "Tool calls & results",
  compaction: "Compaction summary",
  tools: "Tool definitions",
  mcp: "MCP & Code Mode tools",
  other: "Other",
}

export function DialogSessionContext(props: { sessionID: string }) {
  const dialog = useDialog()
  const client = useClient()
  const theme = useTheme()
  const dimensions = useTerminalDimensions()
  const gutter = createMemo(() => sheetGutter(dimensions().width))
  const [loadError, setLoadError] = createSignal<unknown>()
  const [breakdown] = createResource(() =>
    client.api.session.contextBreakdown({ sessionID: props.sessionID }).catch((error) => {
      setLoadError(error)
      return undefined
    }),
  )

  const options = createMemo<DialogSelectOption<string>[]>(() => {
    const info = breakdown()
    if (!info) return []
    return [...summaryRows(info), ...categoryRows(info)].map((row) => ({
      ...row,
      value: `${row.category}:${row.title}`,
      onSelect: () => dialog.clear(),
    }))
  })

  return (
    <DialogSelect
      title="Context"
      options={options()}
      renderFilter={false}
      skipFilter
      locked={Boolean(loadError()) || breakdown.loading}
      emptyView={
        <Switch>
          <Match when={loadError()}>
            <box paddingLeft={gutter()} paddingRight={gutter()}>
              <text fg={theme.text.feedback.error.base} attributes={TextAttributes.BOLD}>
                Could not load the context breakdown
              </text>
              <text fg={theme.text.muted}>{errorMessage(loadError())}</text>
            </box>
          </Match>
          <Match when={breakdown.loading}>
            <box paddingLeft={gutter()} paddingRight={gutter()}>
              <text fg={theme.text.muted}>Loading context…</text>
            </box>
          </Match>
        </Switch>
      }
    />
  )
}

DialogSessionContext.show = (dialog: DialogContext, sessionID: string) =>
  dialog.replace(() => <DialogSessionContext sessionID={sessionID} />)

type Row = { category: string; title: string; description?: string; footer: string }

/** Category sizes are always estimates; `~` marks them, and the numbers right-align in the footer column. */
function categoryRows(info: SessionContextBreakdownInfo): Row[] {
  const window = contextWindow(info)
  return info.categories.map((item) => ({
    category: "By category",
    title: LABELS[item.category],
    footer: amount(item.tokens, true, window),
  }))
}

function summaryRows(info: SessionContextBreakdownInfo): Row[] {
  const window = contextWindow(info)
  const remaining = window > 0 ? Math.max(0, window - info.total) : undefined
  return [
    {
      category: "Totals",
      title: info.limit.input ? "Input limit" : "Context window",
      description: `${info.model.providerID}/${info.model.id}`,
      footer: window > 0 ? amount(window, false) : "unknown",
    },
    ...(info.measured === undefined
      ? []
      : [{ category: "Totals", title: "Last measured", footer: amount(info.measured, false, window) }]),
    { category: "Totals", title: "Next request", footer: amount(info.total, info.estimated, window) },
    ...(remaining === undefined
      ? []
      : [{ category: "Totals", title: "Remaining", footer: amount(remaining, info.estimated, window) }]),
    ...(info.compaction
      ? [
          {
            category: "Totals",
            title: "Latest compaction",
            description: info.compaction.reason,
            footer: Locale.datetime(info.compaction.time),
          },
        ]
      : []),
  ]
}

function contextWindow(info: SessionContextBreakdownInfo) {
  return info.limit.input || info.limit.context
}

function amount(tokens: number, estimated: boolean, window?: number) {
  const value = `${estimated ? "~" : ""}${Locale.number(tokens)}`.padStart(8)
  if (!window) return value
  return `${value} ${`${((tokens / window) * 100).toFixed(1)}%`.padStart(6)}`
}
