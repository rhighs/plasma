import { expect, mock, test } from "bun:test"
import { createElement } from "react"
import { renderToStaticMarkup } from "react-dom/server"

const scroll: Array<Record<string, unknown>> = []

mock.module("react-native", () => ({
  ActivityIndicator: () => null,
  Pressable: () => null,
  ScrollView: (props: Record<string, unknown>) => {
    scroll.push(props)
    return null
  },
  StyleSheet: { hairlineWidth: 1 },
  Text: () => null,
  TextInput: () => null,
  View: (props: { readonly children?: unknown }) => props.children ?? null,
  useColorScheme: () => "dark",
}))

const { Screen } = await import("@supercode/remote-ui/components")

test("every routed screen keeps taps live and lifts content above the keyboard", () => {
  renderToStaticMarkup(createElement(Screen, { title: "New session", children: null }))

  expect(scroll).toHaveLength(1)
  expect(scroll[0].keyboardShouldPersistTaps).toBe("handled")
  expect(scroll[0].automaticallyAdjustKeyboardInsets).toBe(true)
})
