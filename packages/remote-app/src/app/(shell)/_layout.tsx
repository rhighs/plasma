import { Tabs } from "expo-router"
import { Theme } from "@supercode/remote-ui"

/**
 * Five bottom tabs. Non-tab routes are hidden with `href: null` and stay reachable by deep link.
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
