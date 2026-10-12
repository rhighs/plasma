import { createContext, type JSX, useContext } from "solid-js"

export type ClipboardContent = Readonly<{ data: string; mime: string }>
/**
 * "copied": the host clipboard was written, or the terminal confirmed OSC 52 support.
 * "unconfirmed": only an OSC 52 sequence was sent to a terminal that did not report support for it.
 */
export type ClipboardWrite = "copied" | "unconfirmed"
export type ClipboardService = Readonly<{
  read(): Promise<ClipboardContent | undefined>
  write(text: string): Promise<ClipboardWrite>
}>

export const unconfirmedCopy = {
  title: "Copy not confirmed",
  message:
    "Sent via OSC 52, but the terminal did not confirm clipboard support. Enable OSC 52 clipboard access in your terminal (tmux: set -g set-clipboard on).",
  variant: "warning",
} as const

/**
 * A confirmed copy stays silent: the clipboard is not worth a notice. An unconfirmed OSC 52 write
 * still warns, because the terminal may have discarded it.
 */
export function copyNotice(result: ClipboardWrite) {
  return result === "copied" ? undefined : unconfirmedCopy
}

const ClipboardContext = createContext<ClipboardService>()

export function ClipboardProvider(props: { value: ClipboardService; children: JSX.Element }) {
  return <ClipboardContext.Provider value={props.value}>{props.children}</ClipboardContext.Provider>
}

export function useClipboard() {
  const value = useContext(ClipboardContext)
  if (!value) throw new Error("useClipboard must be used within a ClipboardProvider")
  return value
}
