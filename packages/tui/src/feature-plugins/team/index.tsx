/** @jsxImportSource @opentui/solid */
import { Plugin } from "@supercode/plugin/tui"
import { createEffect, createMemo, For, Show } from "solid-js"

export function SidebarTeam(props: { context: Plugin.Context; sessionID: string }) {
  const theme = props.context.theme
  const data = props.context.data
  const team = createMemo(() => data.team.get(props.sessionID))
  const ids = createMemo(() => {
    const info = team()
    return info ? [info.leadSessionID, ...info.members.map((m) => m.sessionID)] : []
  })
  const unread = createMemo(() => ids().reduce((sum, id) => sum + data.team.unread.count(id), 0))
  createEffect(() => void data.team.sync(props.sessionID).catch(() => {}))
  createEffect(() => ids().forEach((id) => void data.team.unread.sync(id).catch(() => {})))

  return (
    <Show when={team()}>
      {(info) => (
        <box>
          <text fg={theme.text.base} wrapMode="none" truncate>
            <b>Team</b> {info().name}
            <Show when={unread() > 0}>
              <span style={{ fg: theme.text.feedback.info.base }}> · {unread()} unread</span>
            </Show>
          </text>
          <For each={info().members}>
            {(m) => {
              const active = () => data.session.status(m.sessionID) === "running"
              const count = () => data.team.unread.count(m.sessionID)
              return (
                <box flexDirection="row" gap={1} minWidth={0}>
                  <text flexShrink={0} fg={active() ? theme.text.feedback.success.base : theme.text.muted}>
                    {active() ? "◆" : "○"}
                  </text>
                  <text fg={theme.text.base} wrapMode="none" truncate flexShrink={1} minWidth={0}>
                    {m.name}
                  </text>
                  <text fg={theme.text.muted} wrapMode="none" flexShrink={0}>
                    {m.agent}
                  </text>
                  <Show when={count() > 0}>
                    <text fg={theme.text.feedback.info.base} wrapMode="none" flexShrink={0}>
                      {count()}✉
                    </text>
                  </Show>
                </box>
              )
            }}
          </For>
        </box>
      )}
    </Show>
  )
}

export default Plugin.define({
  id: "supercode.sidebar.team",
  setup(context) {
    context.ui.slot({
      prepend: "sidebar.content",
      render: (props) => <SidebarTeam context={context} sessionID={props.sessionID} />,
    })
  },
})
