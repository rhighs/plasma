export * as ThemeContext from "./context.js"

import { createContext, useContext, useMemo, type ReactNode } from "react"
import { useColorScheme } from "react-native"
import { resolve } from "./resolve.js"
import type { Scheme, Theme } from "./tokens.js"

/**
 * The theme every screen reads.
 *
 * `useColorScheme` follows the platform in both places this app runs — the
 * operating system on iOS and Android, `prefers-color-scheme` through
 * react-native-web in a browser — so "follow the system" needs no platform file.
 * An explicit `scheme` overrides it, which is what a settings toggle will use.
 */
const context = createContext<Theme>(resolve("light"))

export interface ProviderProps {
  readonly scheme?: Scheme | null
  readonly children: ReactNode
}

export function Provider(props: ProviderProps) {
  const system = useColorScheme()
  const scheme: Scheme = props.scheme ?? (system === "dark" ? "dark" : "light")
  const value = useMemo(() => resolve(scheme), [scheme])
  return <context.Provider value={value}>{props.children}</context.Provider>
}

export function useTheme(): Theme {
  return useContext(context)
}
