import { Bus } from "@supercode/core/bus"
import { Image } from "@supercode/core/image"
import { LocationServiceMap } from "@supercode/core/location-service-map"
import type { LocationServices } from "@supercode/core/location-services"
import { Plugin } from "@supercode/core/plugin"
import { PluginHooks } from "@supercode/core/plugin/hooks"
import { Skill } from "@supercode/core/skill"
import type { Location } from "@supercode/schema/location"
import { makeGlobalNode } from "@supercode/util/effect/app-node"
import { LayerNode } from "@supercode/util/effect/layer-node"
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
