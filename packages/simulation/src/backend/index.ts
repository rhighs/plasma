import { LayerNode } from "@supercode/util/effect/layer-node"
import { makeGlobalNode } from "@supercode/util/effect/app-node"
import { httpClient } from "@supercode/util/effect/app-node-platform"
import { SdkPlugins } from "@supercode/core/plugin/sdk"
import { Config, Effect, FileSystem, Layer } from "effect"
import { HttpClient } from "effect/unstable/http"
import { DriveManifest } from "../manifest"
import { SimulationNetwork } from "./network"
import { SimulationOpenAI } from "./openai"
import { SimulatedProvider } from "./simulated-provider"

// Layer replacements for simulation mode; loaded by dynamic import so it is never loaded eagerly.

export const simulationReplacements: (app: {
  readonly version: string
}) => Effect.Effect<LayerNode.Replacements, Error, FileSystem.FileSystem> = Effect.fn("Simulation.replacements")(
  function* (app: { readonly version: string }) {
    // ModelsDev dies when its catalog fetch fails, so simulation answers it with
    // an empty catalog; providers come from seeded config instead.
    const models = SimulationNetwork.json("GET", "https://models.dev/api.json", {})
    const drive = yield* Config.string("OPENCODE_DRIVE").pipe(Config.withDefault(undefined))
    if (!drive) return [httpClient.replace(SimulationNetwork.layer([models]))] satisfies LayerNode.Replacements

    const manifest = yield* DriveManifest.resolve()
    const networkLayer = Layer.effect(
      HttpClient.HttpClient,
      Effect.gen(function* () {
        const provider = yield* SimulatedProvider.Service
        const network = yield* SimulationNetwork.make([SimulationOpenAI.route(provider), models])
        return network.client
      }),
    ).pipe(
      Layer.provide(
        SimulatedProvider.layerDrive({
          endpoint: manifest.endpoints.backend,
          version: app.version,
        }),
      ),
      // The platform HTTP contract is infallible; a failed driver installation aborts startup.
      Layer.orDie,
    )
    const networkNode = makeGlobalNode({
      service: HttpClient.HttpClient,
      layer: networkLayer,
      deps: [SdkPlugins.node],
    })
    return [httpClient.replace(networkNode)] satisfies LayerNode.Replacements
  },
)

export * as Simulation from "./index"
