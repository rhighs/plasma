import { Database } from "@plasma/core/database/database"
import { DatabaseRetention } from "@plasma/core/database/retention"
import { V1Migration } from "@plasma/core/database/v1-migration"
import { App } from "@plasma/core/app"
import { LayerNode } from "@plasma/util/effect/layer-node"
import { Node } from "@plasma/util/effect/app-node"
import { httpClient } from "@plasma/util/effect/app-node-platform"
import { AppNodeBuilder } from "@plasma/core/effect/app-node-builder"
import { Browser } from "@plasma/core/browser"
import { Bus } from "@plasma/core/bus"
import { EventLogger } from "@plasma/core/event-logger"
import { FileSystemSearch } from "@plasma/core/filesystem/search"
import { Credential } from "@plasma/core/credential"
import { Config } from "@plasma/core/config"
import { PermissionSaved } from "@plasma/core/permission/saved"
import { PtyTicket } from "@plasma/core/pty/ticket"
import { PersistentPty } from "@plasma/core/persistent-pty"
import { Watch } from "@plasma/core/watch"
import { Presentation } from "@plasma/core/presentation"
import { Project } from "@plasma/core/project"
import { Worktree } from "@plasma/core/worktree"
import { RepoSet } from "@plasma/core/repo-set"
import { Session } from "@plasma/core/session"
import { Instance } from "@plasma/core/instance/service"
import { SessionTransfer } from "@plasma/core/session/transfer"
import { SessionNativeImport } from "@plasma/core/session/native-import"
import { ShellSelect } from "@plasma/core/shell/select"
import { Job } from "@plasma/core/job"
import { Channel } from "@plasma/core/channel"
import { Mailbox } from "@plasma/core/mailbox"
import { Task } from "@plasma/core/task"
import { TaskWatchdog } from "@plasma/core/task/watchdog"
import { Team } from "@plasma/core/team"
import { Workflow } from "@plasma/core/workflow"
import { Aclp } from "@plasma/core/aclp/index"
import { Mcp } from "@plasma/core/mcp/index"
import { Global } from "@plasma/util/global"
import { InstructionDiscovery } from "@plasma/core/instruction-discovery"
import { LocationServiceMap } from "@plasma/core/location-service-map"
import { LocationActivity } from "@plasma/core/location-activity"
import { ModelsDev } from "@plasma/core/models-dev"
import { SessionRestart } from "@plasma/core/session/execution/restart"
import { SkillUsage } from "@plasma/core/skill/usage"
import { PluginUpdate } from "@plasma/core/plugin/update"
import { SdkPlugins } from "@plasma/core/plugin/sdk"
import { WellKnown } from "@plasma/core/wellknown"
import { Workspace } from "@plasma/core/workspace"
import { Watcher } from "@plasma/core/filesystem/watcher"
import { HarnessRecovery } from "@plasma/core/harness/recovery"
import { HttpRouter } from "effect/unstable/http"
import { HttpApiBuilder } from "effect/unstable/httpapi"
import { Context, Effect, Layer, Option } from "effect"
import { Api } from "./api"
import { ServerAuth } from "./auth"
import { CorsConfig } from "./cors"
import { handlers } from "./handlers"
import { authorizationLayer } from "./middleware/authorization"
import { schemaErrorLayer } from "./middleware/schema-error"
import { PtyEnvironment } from "./pty-environment"
import { layer } from "./location"
import { formLocationLayer } from "./middleware/form-location"
import { sessionLocationLayer } from "./middleware/session-location"
import { ServerInfo } from "./server-info"
import type { ServerOptions } from "./options"

const applicationServiceNodes = [
  Global.node,
  Database.node,
  DatabaseRetention.node,
  Bus.node,
  EventLogger.node,
  httpClient,
  Job.node,
  Project.node,
  Worktree.node,
  RepoSet.node,
  Session.node,
  Instance.node,
  SessionTransfer.node,
  SessionNativeImport.node,
  SdkPlugins.node,
  PluginUpdate.node,
  PermissionSaved.node,
  PtyTicket.node,
  PersistentPty.node,
  Watch.node,
  Presentation.node,
  Credential.node,
  WellKnown.node,
  PtyEnvironment.node,
  LocationServiceMap.node,
  LocationActivity.node,
  SessionRestart.node,
  SkillUsage.node,
  Workspace.node,
  Task.node,
  TaskWatchdog.node,
  Mailbox.node,
  Channel.node,
  Team.node,
  Workflow.node,
  HarnessRecovery.node,
  Browser.node,
] as const
const applicationServices = LayerNode.group(applicationServiceNodes)

export function createRoutes(
  options: ServerOptions = {},
  serviceURLs: () => ReadonlyArray<string> = () => [],
  overrides: LayerNode.Replacements = [],
) {
  return makeRoutes(
    options.password
      ? ServerAuth.Config.configLayer({ password: Option.some(options.password) })
      : ServerAuth.Config.layer,
    options,
    serviceURLs,
    overrides,
  )
}

type InstanceNode = (
  replacements: () => LayerNode.Replacements,
) => LayerNode.Provider<Instance.Service, never, typeof Node.tags.values.global>

export function createEmbeddedRoutes(
  options: ServerOptions = {},
  overrides: LayerNode.Replacements = [],
  instances?: InstanceNode,
) {
  return makeRoutes(ServerAuth.Config.configLayer({ password: Option.none() }), options, () => [], overrides, instances)
}

function makeRoutes<AuthError, AuthServices>(
  auth: Layer.Layer<ServerAuth.Config, AuthError, AuthServices>,
  options: ServerOptions,
  serviceURLs: () => ReadonlyArray<string>,
  // Runtime-profile replacements applied after the standard set, so later entries win.
  overrides: LayerNode.Replacements,
  instances?: InstanceNode,
) {
  const standard: LayerNode.Replacements = [
    Database.node.replace(Database.configured(options.database)),
    PersistentPty.node.replace(PersistentPty.configured(options.pty)),
    Bus.node.replace(Bus.configured({ persist: options.events?.persist })),
    App.node.replace(App.configured(options.app)),
    ModelsDev.node.replace(ModelsDev.configured(options.models)),
    Watcher.node.replace(Watcher.configured({ enabled: options.fs?.filewatcher })),
    FileSystemSearch.node.replace(FileSystemSearch.configured({ fff: options.fs?.fff })),
    Global.node.replace(Global.layerWith(options.config?.directory ? { config: options.config.directory } : {})),
    Config.node.replace(
      Config.configured({
        project: options.config?.project,
        file: options.config?.file,
        content: options.config?.content,
      }),
    ),
    InstructionDiscovery.node.replace(InstructionDiscovery.configured({ project: options.config?.project })),
    ShellSelect.node.replace(ShellSelect.configured({ gitbash: options.windows?.gitbash })),
    Mcp.node.replace(
      Mcp.configured({
        clientInfo: {
          name: options.app?.name ?? "plasma",
          version: options.app?.version ?? "unknown",
        },
      }),
    ),
    Aclp.node.replace(
      Aclp.configured({
        clientInfo: {
          name: options.app?.name ?? "plasma",
          version: options.app?.version ?? "unknown",
        },
      }),
    ),
  ]
  const build = (overrides: LayerNode.Replacements) => {
    const replacements: LayerNode.Replacements = [
      ...standard,
      // Private instances resolve this list lazily so they inherit the complete host graph, including the selector.
      ...(instances ? [Instance.node.replace(instances(() => replacements))] : []),
      ...overrides,
    ]
    return AppNodeBuilder.build(applicationServices, replacements)
  }
  const serviceLayer = options.simulation
    ? Layer.unwrap(
        Effect.gen(function* () {
          const { simulationReplacements } = yield* Effect.promise(() => import("@plasma/simulation/backend"))
          const simulation = yield* simulationReplacements({ version: App.make(options.app).version })
          return build([...overrides, ...simulation])
        }),
      )
    : build(overrides)
  return serviceLayer.pipe(
    Layer.flatMap((context) => {
      const services = Layer.succeedContext(context)
      const requestServices = Layer.merge(
        Layer.succeedContext(
          Context.pick(
            Database.Service,
            Credential.Service,
            PermissionSaved.Service,
            PluginUpdate.Service,
            Project.Service,
            LocationServiceMap.Service,
            SkillUsage.Service,
            WellKnown.Service,
          )(context),
        ),
        ServerInfo.layer(serviceURLs, Context.get(context, Global.Service).tmp, options.app),
      )
      const api = HttpApiBuilder.layer(Api, { openapiPath: "/openapi.json" }).pipe(
        Layer.provide(handlers.pipe(Layer.provide(services), Layer.provide(Layer.succeed(CorsConfig, options)))),
        Layer.provide(formLocationLayer),
        Layer.provide(sessionLocationLayer),
        Layer.provide(layer),
        Layer.provide(authorizationLayer),
        Layer.provide(schemaErrorLayer),
        Layer.provide(auth),
        HttpRouter.provideRequest(requestServices),
        Layer.provideMerge(services),
        Layer.provideMerge(HttpRouter.layer),
      )
      return Layer.merge(api, V1Migration.layer.pipe(Layer.provide(services)))
    }),
  )
}
