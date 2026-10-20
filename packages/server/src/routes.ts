import { Database } from "@supercode/core/database/database"
import { V1Migration } from "@supercode/core/database/v1-migration"
import { App } from "@supercode/core/app"
import { LayerNode } from "@supercode/util/effect/layer-node"
import { Node } from "@supercode/util/effect/app-node"
import { httpClient } from "@supercode/util/effect/app-node-platform"
import { AppNodeBuilder } from "@supercode/core/effect/app-node-builder"
import { Browser } from "@supercode/core/browser"
import { Bus } from "@supercode/core/bus"
import { EventLogger } from "@supercode/core/event-logger"
import { FileSystemSearch } from "@supercode/core/filesystem/search"
import { Credential } from "@supercode/core/credential"
import { Config } from "@supercode/core/config"
import { PermissionSaved } from "@supercode/core/permission/saved"
import { PtyTicket } from "@supercode/core/pty/ticket"
import { PersistentPty } from "@supercode/core/persistent-pty"
import { Watch } from "@supercode/core/watch"
import { Presentation } from "@supercode/core/presentation"
import { Project } from "@supercode/core/project"
import { Worktree } from "@supercode/core/worktree"
import { RepoSet } from "@supercode/core/repo-set"
import { Session } from "@supercode/core/session"
import { Instance } from "@supercode/core/instance/service"
import { SessionTransfer } from "@supercode/core/session/transfer"
import { SessionNativeImport } from "@supercode/core/session/native-import"
import { ShellSelect } from "@supercode/core/shell/select"
import { Job } from "@supercode/core/job"
import { Channel } from "@supercode/core/channel"
import { Mailbox } from "@supercode/core/mailbox"
import { Task } from "@supercode/core/task"
import { Team } from "@supercode/core/team"
import { Workflow } from "@supercode/core/workflow"
import { Csp } from "@supercode/core/csp/index"
import { Mcp } from "@supercode/core/mcp/index"
import { Global } from "@supercode/util/global"
import { InstructionDiscovery } from "@supercode/core/instruction-discovery"
import { LocationServiceMap } from "@supercode/core/location-service-map"
import { LocationActivity } from "@supercode/core/location-activity"
import { ModelsDev } from "@supercode/core/models-dev"
import { SessionRestart } from "@supercode/core/session/execution/restart"
import { SkillUsage } from "@supercode/core/skill/usage"
import { PluginUpdate } from "@supercode/core/plugin/update"
import { SdkPlugins } from "@supercode/core/plugin/sdk"
import { WellKnown } from "@supercode/core/wellknown"
import { Workspace } from "@supercode/core/workspace"
import { Watcher } from "@supercode/core/filesystem/watcher"
import { HarnessRecovery } from "@supercode/core/harness/recovery"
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
          name: options.app?.name ?? "supercode",
          version: options.app?.version ?? "unknown",
        },
      }),
    ),
    Csp.node.replace(
      Csp.configured({
        clientInfo: {
          name: options.app?.name ?? "supercode",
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
          const { simulationReplacements } = yield* Effect.promise(() => import("@supercode/simulation/backend"))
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
