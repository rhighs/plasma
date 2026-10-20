export * as ThemeContext from "./context.js"

import { createContext, useContext, useMemo, type ReactNode } from "react"
import { useColorScheme } from "react-native"
import { resolve, type ResolveOptions } from "./resolve.js"
import type { Scheme, Theme } from "./tokens.js"

/**
 * The theme every screen reads. It follows the system scheme unless `scheme` is
 * set. `accent`, `diff` and `overrides` customise the theme; roles left out keep
 * their scheme value.
 */
const context = createContext<Theme>(resolve("light"))

export interface ProviderProps extends ResolveOptions {
  readonly scheme?: Scheme | null
  readonly children: ReactNode
}

export function Provider(props: ProviderProps) {
  const system = useColorScheme()
  const scheme: Scheme = props.scheme ?? (system === "dark" ? "dark" : "light")
  const value = useMemo(
    () => resolve(scheme, { accent: props.accent, diff: props.diff, overrides: props.overrides }),
    [scheme, props.accent, props.diff, props.overrides],
  )
  return <context.Provider value={value}>{props.children}</context.Provider>
}

export function useTheme(): Theme {
  return useContext(context)
}
