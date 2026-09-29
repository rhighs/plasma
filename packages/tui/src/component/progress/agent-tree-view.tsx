import type { ResolvedTheme } from "@supercode/theme/tui"
import { Index, Show } from "solid-js"
import { stringWidth } from "../../util/string-width"
import type { AgentRow, AgentTree } from "./agent-tree"
import { clock, count, GLYPH, SEP } from "./format"
import { tone } from "./pipeline-view"

const meta = (row: AgentRow) =>
  [row.elapsed === undefined ? "" : clock(row.elapsed), row.tokens ? count(row.tokens) : ""].filter(Boolean).join(SEP)

export function AgentTreeView(props: {
  theme: ResolvedTheme
  tree: AgentTree
  pulse: string
  selected?: number
  onOpen?: (sessionID: string) => void
}) {
  const t = () => props.theme
  const nameWidth = () => Math.max(0, ...props.tree.rows.map((r) => stringWidth(r.prefix + r.name)))
  return (
    <Show when={props.tree.rows.length > 0 || props.tree.idle > 0}>
      <box flexDirection="column" flexShrink={0}>
        <Index each={props.tree.rows}>
          {(item, idx) => {
            const selected = () => props.selected === idx
            const finished = () => item().mark === "done" || item().mark === "failed"
            return (
              <box
                height={1}
                flexDirection="row"
                gap={2}
                backgroundColor={selected() ? t().background.action.primary.focused : undefined}
                onMouseUp={() => {
                  const id = item().sessionID
                  if (id) props.onOpen?.(id)
                }}
              >
                <text wrapMode="none" flexShrink={0}>
                  <span> </span>
                  <span style={{ fg: t().text.muted }}>{item().prefix}</span>
                  <span style={{ fg: tone(t(), item().mark === "done" ? "pending" : item().mark) }}>
                    {item().mark === "active" ? props.pulse : GLYPH[item().mark]}{" "}
                  </span>
                  <span
                    style={{
                      fg: selected() ? t().text.action.primary.focused : finished() ? t().text.muted : t().text.base,
                    }}
                  >
                    {item().name}
                    {" ".repeat(Math.max(0, nameWidth() - stringWidth(item().prefix + item().name)))}
                  </span>
                </text>
                <text wrapMode="none" truncate flexGrow={1} flexShrink={1} minWidth={0} fg={t().text.muted}>
                  {item().activity}
                </text>
                <Show when={meta(item())}>
                  <text wrapMode="none" flexShrink={0} fg={t().text.muted}>
                    {meta(item())}
                  </text>
                </Show>
              </box>
            )
          }}
        </Index>
        <Show when={props.tree.idle > 0}>
          <text height={1} wrapMode="none" fg={t().text.muted}>
            {"  "}
            {GLYPH.pending} {props.tree.idle} idle
          </text>
        </Show>
      </box>
    </Show>
  )
}
