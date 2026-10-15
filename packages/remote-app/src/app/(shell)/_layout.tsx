import { Tabs } from "expo-router"
import { Theme } from "@supercode/remote-ui"

/**
 * The phone's shell: five bottom tabs in the reference mould — Home, Activity,
 * New session in the centre, Search, Settings.
 *
 * The routes that are not tabs (pairing, and the session and diff screens under
 * `machine/`) are hidden from the bar with `href: null` so the tab set stays
 * five items while every route remains reachable and deep-linkable.
 */
export default function ShellTabsLayout() {
  const theme = Theme.useTheme()
  return (
    <Tabs
      screenOptions={{
        headerShown: false,
        tabBarActiveTintColor: theme.action.primary,
        tabBarInactiveTintColor: theme.text.muted,
        tabBarLabelStyle: { fontSize: theme.type.size.xs },
        tabBarStyle: {
          backgroundColor: theme.background.surface,
          borderTopColor: theme.border.subtle,
          minHeight: 56,
        },
      }}
    >
      <Tabs.Screen name="index" options={{ title: "Home" }} />
      <Tabs.Screen name="inbox" options={{ title: "Activity" }} />
      <Tabs.Screen name="new" options={{ title: "New" }} />
      <Tabs.Screen name="search" options={{ title: "Search" }} />
      <Tabs.Screen name="settings" options={{ title: "Settings" }} />
      <Tabs.Screen name="pair" options={{ href: null }} />
      <Tabs.Screen name="machine" options={{ href: null }} />
    </Tabs>
  )
}
