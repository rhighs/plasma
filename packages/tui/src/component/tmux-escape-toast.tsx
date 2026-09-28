import { execFile } from "node:child_process"
import { onMount } from "solid-js"
import { useTuiTerminalEnvironment } from "../context/runtime"
import { useStorage } from "../context/storage"
import { useToast } from "../ui/toast"

export function escapeTime(env: NodeJS.ProcessEnv = process.env, timeout = 300): Promise<number | undefined> {
  return new Promise((resolve) => {
    execFile("tmux", ["show", "-sv", "escape-time"], { env, timeout, killSignal: "SIGKILL" }, (err, out) => {
      if (err) return resolve(undefined)
      const ms = Number.parseInt(out.trim(), 10)
      resolve(Number.isFinite(ms) ? ms : undefined)
    })
  })
}

export function TmuxEscapeToast(props: { probe?: () => Promise<number | undefined> }) {
  const env = useTuiTerminalEnvironment()
  const toast = useToast()
  const [seen, update] = useStorage().store<{ escapeTime?: number }>("tmux", { initial: {} })

  onMount(() => {
    if (env.multiplexer !== "tmux") return
    void (props.probe ?? escapeTime)().then((ms) => {
      if (ms === undefined || ms <= 50 || seen.escapeTime === ms) return
      toast.show({
        variant: "warning",
        message: `tmux escape-time is ${ms}ms, so Esc will lag. Add \`set -sg escape-time 10\` to ~/.tmux.conf and reload tmux.`,
        duration: 10_000,
      })
      void update((draft) => {
        draft.escapeTime = ms
      })
    })
  })

  return null
}
