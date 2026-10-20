import type { ReactNode } from "react"
import { ScrollView, Text, View } from "react-native"
import { useTheme } from "../theme/index.js"

/**
 * The page frame every screen sits in: one heading, an optional second line, and a scrolling body.
 * It uses `ScrollView` rather than a virtualized list, since `FlatList` is not optimized for react-native-web.
 */
export interface ScreenProps {
  readonly title: string
  readonly subtitle?: string
  readonly header?: ReactNode
  readonly children: ReactNode
}

export function Screen(props: ScreenProps) {
  const theme = useTheme()
  return (
    <View style={{ backgroundColor: theme.background.canvas, flex: 1 }}>
      <View
        style={{
          borderBottomColor: theme.border.subtle,
          borderBottomWidth: 1,
          gap: theme.space.xs,
          paddingHorizontal: theme.space.lg,
          paddingVertical: theme.space.md,
        }}
      >
        <Text
          accessibilityRole="header"
          style={{ color: theme.text.primary, fontSize: theme.type.size.lg, fontWeight: theme.type.weight.semibold }}
        >
          {props.title}
        </Text>
        {props.subtitle === undefined ? null : (
          <Text style={{ color: theme.text.secondary, fontSize: theme.type.size.sm }}>{props.subtitle}</Text>
        )}
        {props.header}
      </View>
      <ScrollView
        automaticallyAdjustKeyboardInsets
        keyboardShouldPersistTaps="handled"
        contentContainerStyle={{ paddingBottom: theme.space.xxl, paddingTop: theme.space.md }}
      >
        {props.children}
      </ScrollView>
    </View>
  )
}
