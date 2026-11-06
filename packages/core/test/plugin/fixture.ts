import { Channel } from "@plasma/core/channel"
import { Mailbox } from "@plasma/core/mailbox"
import { Task } from "@plasma/core/task"
import { TaskRunner } from "@plasma/core/task/runner"
import { Team } from "@plasma/core/team"
import { Workflow } from "@plasma/core/workflow"
import { Agent } from "@plasma/core/agent"
import { AISDK } from "@plasma/core/aisdk"
import { Command } from "@plasma/core/command"
import { Config } from "@plasma/core/config"
import { Credential } from "@plasma/core/credential"
import { LayerNodePlatform } from "@plasma/util/effect/app-node-platform"
import { AppProcess } from "@plasma/util/process"
import { LayerNode } from "@plasma/util/effect/layer-node"
import { Bus } from "@plasma/core/bus"
import { FileSystem } from "@plasma/core/filesystem"
import { FSUtil } from "@plasma/util/fs-util"
import { Form } from "@plasma/core/form"
import { Generate } from "@plasma/core/generate"
import { Integration } from "@plasma/core/integration"
import { KV } from "@plasma/core/kv"
import { Location } from "@plasma/core/location"
import { Mcp } from "@plasma/core/mcp/index"
import { Model } from "@plasma/core/model"
import { Npm } from "@plasma/util/npm"
import { Plugin } from "@plasma/core/plugin"
import { PluginHooks } from "@plasma/core/plugin/hooks"
import { Provider } from "@plasma/core/provider"
import { Session } from "@plasma/core/session"
import { PersistentPty } from "@plasma/core/persistent-pty"
import { LocationServiceMap } from "@plasma/core/location-service-map"
import { AppNodeBuilder } from "@plasma/core/effect/app-node-builder"
import { Permission } from "@plasma/core/permission"
import { Reference } from "@plasma/core/reference"
import { Rpc } from "@plasma/core/rpc"
import { Skill } from "@plasma/core/skill"
import { SkillDiscovery } from "@plasma/core/skill/discovery"
import { SkillUsage } from "@plasma/core/skill/usage"
import { Watcher } from "@plasma/core/filesystem/watcher"
import { Tool } from "@plasma/core/tool"
import { Vcs } from "@plasma/core/vcs"
import { WebSearch } from "@plasma/core/websearch"
import { Worktree } from "@plasma/core/worktree"
import { WorktreeStrategies } from "@plasma/core/worktree/strategies"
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
