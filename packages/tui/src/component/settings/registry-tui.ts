import { tuiSetting } from "./registry"

export const entries = [
  tuiSetting({
    tab: "general",
    group: "Session",
    label: "Verbosity",
    description: "How much tool activity the transcript shows.",
    kind: "choice",
    path: ["session", "verbosity"],
    default: "medium",
    values: ["low", "medium", "high"],
    keywords: ["detail", "activity", "summary", "transcript"],
  }),
  tuiSetting({
    tab: "general",
    group: "Input",
    label: "Scroll speed",
    description: "Distance scrolled per input tick. ←/→ step it; Enter types a value.",
    kind: "number",
    path: ["scroll", "speed"],
    default: 3,
    step: 0.25,
    min: 0.25,
    max: 10,
    format: (value) => Number(value).toFixed(2),
    keywords: ["scrolling"],
  }),
  tuiSetting({
    tab: "appearance",
    group: "Motion",
    label: "Animations",
    description: "Animate spinners, shimmers and transitions.",
    kind: "toggle",
    path: ["animations"],
    default: false,
    keywords: ["motion", "effects"],
  }),
]
