import { useEffect, useState } from "react"
import { Slot, usePathname, useRouter } from "expo-router"
import { Pressable, ScrollView, Text, useWindowDimensions, View } from "react-native"
import { Theme } from "@supercode/remote-ui"
import { Chip, Divider } from "@supercode/remote-ui/components"
import { SessionList } from "@supercode/remote-ui/screens"
import { Paths } from "@supercode/remote-ui"
import { sessionFromPath } from "../../navigation.js"

const navigation = [
  { href: "/inbox", label: "Inbox" },
  { href: "/new", label: "New session" },
  { href: "/search", label: "Search" },
  { href: "/settings", label: "Settings" },
]

/**
 * The browser's shell: a sidebar whose body is the session list, grouped by
 * what needs attention and then by recency, with the routed screen in the main
 * pane.
 *
 * It collapses to a drawer below tablet width. That is the correction the
 * reference audit paid for: a fixed desktop sidebar inherited by a phone —
 * 288 points wide with no menu button — is the single worst thing that audit
 * found, so the narrow case is designed here rather than inherited.
 */
export default function WebShellLayout() {
  const theme = Theme.useTheme()
  const router = useRouter()
  const pathname = usePathname()
  const { width } = useWindowDimensions()
  const narrow = width < 800
  const [drawer, setDrawer] = useState(false)

  // Navigating closes the drawer, so a tap never leaves it covering the screen.
  useEffect(() => setDrawer(false), [pathname])

  const sessions = sessionFromPath(pathname)

  const body = (
    <View style={{ backgroundColor: theme.background.surface, flex: 1, gap: theme.space.md, height: "100%" }}>
      <View style={{ gap: theme.space.sm, paddingHorizontal: theme.space.lg, paddingTop: theme.space.lg }}>
        <Pressable accessibilityRole="button" onPress={() => router.push("/")}>
          <Text
            style={{ color: theme.text.primary, fontSize: theme.type.size.lg, fontWeight: theme.type.weight.semibold }}
          >
            Supercode Remote
          </Text>
        </Pressable>
        <View style={{ flexDirection: "row", flexWrap: "wrap", gap: theme.space.sm }}>
          {navigation.map((item) => (
            <Chip
              key={item.href}
              label={item.label}
              selected={pathname === item.href || pathname.startsWith(`${item.href}/`)}
              onPress={() => router.push(item.href)}
            />
          ))}
        </View>
      </View>
      <Divider />
      <ScrollView contentContainerStyle={{ paddingBottom: theme.space.xxl }}>
        <SessionList
          selectedSessionID={sessions?.sessionID}
          onOpenSession={(machineID, sessionID) => router.push(Paths.sessionPath(machineID, sessionID))}
          onPair={() => router.push("/pair")}
          onNewSession={() => router.push("/new")}
        />
      </ScrollView>
    </View>
  )

  if (narrow) {
    return (
      <View style={{ backgroundColor: theme.background.canvas, flex: 1 }}>
        <View
          style={{
            alignItems: "center",
            backgroundColor: theme.background.surface,
            borderBottomColor: theme.border.subtle,
            borderBottomWidth: 1,
            flexDirection: "row",
            gap: theme.space.md,
            minHeight: 52,
            paddingHorizontal: theme.space.md,
          }}
        >
          <Pressable
            accessibilityRole="button"
            accessibilityLabel="Show sessions and navigation"
            onPress={() => setDrawer((open) => !open)}
            style={{
              alignItems: "center",
              borderColor: theme.border.default,
              borderRadius: theme.radius.sm,
              borderWidth: 1,
              height: 44,
              justifyContent: "center",
              width: 44,
            }}
          >
            <Text style={{ color: theme.text.primary, fontSize: theme.type.size.lg }}>☰</Text>
          </Pressable>
          <Text
            style={{ color: theme.text.primary, fontSize: theme.type.size.md, fontWeight: theme.type.weight.medium }}
          >
            Supercode Remote
          </Text>
        </View>
        {drawer ? (
          <View
            style={{
              backgroundColor: theme.background.surface,
              borderColor: theme.border.default,
              borderRadius: theme.radius.md,
              borderWidth: 1,
              bottom: theme.space.md,
              left: theme.space.md,
              position: "absolute",
              top: 60,
              width: 320,
              zIndex: 10,
            }}
          >
            {body}
          </View>
        ) : null}
        <Slot />
      </View>
    )
  }

  return (
    <View style={{ backgroundColor: theme.background.canvas, flex: 1, flexDirection: "row" }}>
      <View
        style={{
          borderRightColor: theme.border.subtle,
          borderRightWidth: 1,
          width: 320,
        }}
      >
        {body}
      </View>
      <View style={{ flex: 1 }}>
        <Slot />
      </View>
    </View>
  )
}
