import { Bus } from "@plasma/core/bus"
import { Image } from "@plasma/core/image"
import { LocationServiceMap } from "@plasma/core/location-service-map"
import type { LocationServices } from "@plasma/core/location-services"
import { Plugin } from "@plasma/core/plugin"
import { PluginHooks } from "@plasma/core/plugin/hooks"
import { Skill } from "@plasma/core/skill"
import type { Location } from "@plasma/schema/location"
import { makeGlobalNode } from "@plasma/util/effect/app-node"
import { LayerNode } from "@plasma/util/effect/layer-node"
import { Effect, Layer, LayerMap } from "effect"

// Plain-prompt unit fixtures use virtual directories.
export const promptLocationNode = makeGlobalNode({
  service: LocationServiceMap.Service,
  layer: Layer.effect(
    LocationServiceMap.Service,
    Effect.gen(function* () {
      const bus = yield* Bus.Service
      return yield* LayerMap.make(
        (_ref: Location.Ref) =>
          LayerNode.compile(LayerNode.group([PluginHooks.node, Image.node, Skill.node, Plugin.node]), {
            replacements: [
              Bus.node.replace(Layer.succeed(Bus.Service, bus)),
              Plugin.node.replace(Layer.mock(Plugin.Service, { awaitActivation: Effect.void })),
            ],
          }) as Layer.Layer<LocationServices>,
      )
    }),
  ),
  deps: [Bus.node],
})
