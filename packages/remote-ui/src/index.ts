/**
 * The shared component and screen layer for the web and mobile remote clients.
 *
 * Screens are written once against React Native primitives and read their
 * colours, spacing and type from the theme; the app packages supply the
 * platform shell, the credentials, the lifecycle adapter and the routes.
 *
 * Nothing here imports Expo, a DOM API, a Node or Bun built-in, or the local
 * agent runtime. A bundling test enforces the first three.
 */
export * as Components from "./components/index.js"
export * as Data from "./data/index.js"
export * as Paths from "./paths.js"
export * as Remote from "./remote/index.js"
export * as Screens from "./screens/index.js"
export * as Theme from "./theme/index.js"
