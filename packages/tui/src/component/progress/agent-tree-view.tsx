import type { ResolvedTheme } from "@supercode/theme/tui"
import { Index, Show } from "solid-js"
import { stringWidth } from "../../util/string-width"
import type { AgentTreeRow } from "./agent-tree"
import { clock, count, GLYPH, SEP } from "./format"
import { tone } from "./pipeline-view"

const meta = (row: AgentTreeRow) =>
  [row.elapsed === undefined ? "" : clock(row.elapsed), row.tokens ? count(row.tokens) : ""].filter(Boolean).join(SEP)

export function AgentTreeView(props: {
  theme: ResolvedTheme
  rows: AgentTreeRow[]
  pulse: string
  idle?: number
  onOpen?: (sessionID: string) => void
}) {
  const t = () => props.theme
  const nameWidth = () =>
    Math.max(0, ...props.rows.map((row) => stringWidth((row.root ? " " : row.prefix) + row.name)))
  const marker = (row: AgentTreeRow) => (row.cursor ? "▸" : row.here ? "▍" : " ")
  return (
    <Show when={props.rows.length > 0 || (props.idle ?? 0) > 0}>
      <box flexDirection="column" flexShrink={0}>
        <Index each={props.rows}>
          {(item) => {
            const row = () => item()
            const finished = () => row().mark === "done" || row().mark === "failed"
            return (
              <box
                height={1}
                flexDirection="row"
                gap={2}
                backgroundColor={row().cursor ? t().background.action.primary.focused : undefined}
                onMouseUp={() => {
                  const id = row().sessionID
                  if (id) props.onOpen?.(id)
                }}
              >
                <text wrapMode="none" flexShrink={0}>
                  <span> </span>
                  <span
                    style={{
                      fg: row().cursor
                        ? t().text.action.primary.focused
                        : row().here
                          ? t().hue.accent[500]
                          : t().text.muted,
                    }}
                  >
                    {marker(row())}
                  </span>
                  <span style={{ fg: t().text.muted }}>{row().root ? (row().name ? " " : "") : row().prefix}</span>
                  <Show when={!row().root}>
                    <span style={{ fg: tone(t(), row().mark === "done" ? "pending" : row().mark) }}>
                      {row().mark === "active" ? props.pulse : GLYPH[row().mark]}{" "}
                    </span>
                  </Show>
                  <span
                    style={{
                      fg: row().cursor
                        ? t().text.action.primary.focused
                        : row().here
                          ? t().text.base
                          : finished()
                            ? t().text.muted
                            : t().text.base,
                    }}
                  >
                    {row().name}
                    {" ".repeat(
                      Math.max(0, nameWidth() - stringWidth((row().root ? " " : row().prefix) + row().name)),
                    )}
                  </span>
                </text>
                <text wrapMode="none" truncate flexGrow={1} flexShrink={1} minWidth={0} fg={t().text.muted}>
                  {row().activity}
                </text>
                <Show when={meta(row())}>
                  <text wrapMode="none" flexShrink={0} fg={t().text.muted}>
                    {meta(row())}
                  </text>
                </Show>
              </box>
            )
          }}
        </Index>
        <Show when={(props.idle ?? 0) > 0}>
          <text height={1} wrapMode="none" fg={t().text.muted}>
            {"  "}
            {GLYPH.pending} {props.idle} idle
          </text>
        </Show>
      </box>
    </Show>
  )
}
