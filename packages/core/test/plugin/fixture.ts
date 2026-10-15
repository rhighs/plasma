import { Channel } from "@supercode/core/channel"
import { Mailbox } from "@supercode/core/mailbox"
import { Task } from "@supercode/core/task"
import { TaskRunner } from "@supercode/core/task/runner"
import { Team } from "@supercode/core/team"
import { Workflow } from "@supercode/core/workflow"
import { Agent } from "@supercode/core/agent"
import { AISDK } from "@supercode/core/aisdk"
import { Command } from "@supercode/core/command"
import { Config } from "@supercode/core/config"
import { Credential } from "@supercode/core/credential"
import { LayerNodePlatform } from "@supercode/util/effect/app-node-platform"
import { AppProcess } from "@supercode/util/process"
import { LayerNode } from "@supercode/util/effect/layer-node"
import { Bus } from "@supercode/core/bus"
import { FileSystem } from "@supercode/core/filesystem"
import { FSUtil } from "@supercode/util/fs-util"
import { Form } from "@supercode/core/form"
import { Generate } from "@supercode/core/generate"
import { Integration } from "@supercode/core/integration"
import { KV } from "@supercode/core/kv"
import { Location } from "@supercode/core/location"
import { Mcp } from "@supercode/core/mcp/index"
import { Model } from "@supercode/core/model"
import { Npm } from "@supercode/util/npm"
import { Plugin } from "@supercode/core/plugin"
import { PluginHooks } from "@supercode/core/plugin/hooks"
import { Provider } from "@supercode/core/provider"
import { Session } from "@supercode/core/session"
import { PersistentPty } from "@supercode/core/persistent-pty"
import { LocationServiceMap } from "@supercode/core/location-service-map"
import { AppNodeBuilder } from "@supercode/core/effect/app-node-builder"
import { Permission } from "@supercode/core/permission"
import { Reference } from "@supercode/core/reference"
import { Rpc } from "@supercode/core/rpc"
import { Skill } from "@supercode/core/skill"
import { SkillDiscovery } from "@supercode/core/skill/discovery"
import { SkillUsage } from "@supercode/core/skill/usage"
import { Watcher } from "@supercode/core/filesystem/watcher"
import { Tool } from "@supercode/core/tool"
import { Vcs } from "@supercode/core/vcs"
import { WebSearch } from "@supercode/core/websearch"
import { Worktree } from "@supercode/core/worktree"
import { WorktreeStrategies } from "@supercode/core/worktree/strategies"
import { Effect, Layer } from "effect"
import { tempLocationLayer } from "../fixture/location"
import { emptyMcpLayer } from "../fixture/mcp"

const npmLayer = Layer.succeed(
  Npm.Service,
  Npm.Service.of({
    add: (name) => Effect.succeed({ directory: "", name }),
    resolve: (name) => Effect.succeed({ directory: "", name }),
    check: () => Effect.succeed(false),
    update: (name) => Effect.succeed({ directory: "", name }),
    which: () => Effect.undefined,
  }),
)

const generateLayer = Layer.succeed(Generate.Service, Generate.Service.of({ text: () => Effect.succeed("") }))

const permissionLayer = Layer.succeed(
  Permission.Service,
  Permission.Service.of({
    close: Effect.void,
    ask: (input) => Effect.succeed({ id: input.id ?? Permission.ID.create(), effect: "ask" }),
    assert: () => Effect.void,
    reply: () => Effect.void,
    get: () => Effect.succeed(undefined),
    forSession: () => Effect.succeed([]),
    list: () => Effect.succeed([]),
  }),
)

export const pluginTestLayer = (replacements: LayerNode.Replacements = []) =>
  AppNodeBuilder.build(
    LayerNode.group([
      AppProcess.node,
      FileSystem.node,
      FSUtil.node,
      Location.node,
      Npm.node,
      Credential.node,
      Bus.node,
      Form.node,
      Generate.node,
      LayerNodePlatform.httpClient,
      Plugin.node,
      Agent.node,
      AISDK.node,
      Provider.node,
      Model.node,
      Command.node,
      Integration.node,
      KV.node,
      Mcp.node,
      Session.node,
      PersistentPty.node,
      LocationServiceMap.node,
      Permission.node,
      PluginHooks.node,
      Reference.node,
      Rpc.node,
      Skill.node,
      SkillDiscovery.node,
      SkillUsage.node,
      Tool.node,
      Vcs.node,
      Watcher.node,
      WebSearch.node,
      Worktree.node,
      WorktreeStrategies.node,
      Task.node,
      TaskRunner.node,
      Mailbox.node,
      Channel.node,
      Team.node,
      Workflow.node,
    ]),
    [
      Location.node.replace(tempLocationLayer),
      Npm.node.replace(npmLayer),
      Config.node.replace(Config.testLayer()),
      Mcp.node.replace(emptyMcpLayer),
      Generate.node.replace(generateLayer),
      Permission.node.replace(permissionLayer),
      ...replacements,
    ],
  )

export const PluginTestLayer = pluginTestLayer()
