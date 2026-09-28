import { parseThemeDocument, type ModeDefinition, type ThemeDocument } from "@supercode/theme/tui"
import type { ThemeV1Json } from "@supercode/theme/tui/v1"
import dracula from "./dracula.json" with { type: "json" }
import github from "./github.json" with { type: "json" }
import supercodeV1Source from "./supercode-v1.json" with { type: "json" }
import supercodeV2Source from "./supercode-v2.json" with { type: "json" }
import tokyonight from "./tokyonight.json" with { type: "json" }

export const supercodeV1 = supercodeV1Source as ThemeV1Json

export const v1Themes: Record<string, ThemeV1Json> = { dracula, github, tokyonight, supercode: supercodeV1 }

export const supercodeV2 = parseThemeDocument(supercodeV2Source, "supercode") as ThemeDocument & {
  readonly light: ModeDefinition
  readonly dark: ModeDefinition
}
