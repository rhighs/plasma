import PromptBtw from "../feature-plugins/prompt/btw"
import PromptFooter from "../feature-plugins/prompt/footer"
import Orchestration from "../feature-plugins/orchestration"
import DiffViewer from "../feature-plugins/system/diff-viewer"
import TurnReview from "../feature-plugins/system/turn-review"
import Notifications from "../feature-plugins/system/notifications"
import Plugins from "../feature-plugins/system/plugins"
import Latex from "@supercode/latex/plugin"
import Merman from "@supercode/merman/plugin"

export const builtins = [
  PromptFooter,
  PromptBtw,
  Orchestration,
  Notifications,
  Plugins,
  Merman,
  Latex,
  DiffViewer,
  TurnReview,
]
