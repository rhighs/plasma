import HomeFooter from "../feature-plugins/home/footer"
import PromptBtw from "../feature-plugins/prompt/btw"
import PromptFooter from "../feature-plugins/prompt/footer"
import SidebarContext from "../feature-plugins/sidebar/context"
import SidebarFooter from "../feature-plugins/sidebar/footer"
import SidebarMcp from "../feature-plugins/sidebar/mcp"
import Orchestration from "../feature-plugins/orchestration"
import SidebarTeam from "../feature-plugins/team"
import DiffViewer from "../feature-plugins/system/diff-viewer"
import TurnReview from "../feature-plugins/system/turn-review"
import Notifications from "../feature-plugins/system/notifications"
import Plugins from "../feature-plugins/system/plugins"
import Latex from "@supercode/latex/plugin"
import Merman from "@supercode/merman/plugin"

export const builtins = [
  HomeFooter,
  PromptFooter,
  PromptBtw,
  Orchestration,
  SidebarTeam,
  SidebarContext,
  SidebarMcp,
  SidebarFooter,
  Notifications,
  Plugins,
  Merman,
  Latex,
  DiffViewer,
  TurnReview,
]
