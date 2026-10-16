#!/usr/bin/env bun
/**
 * End-to-end probe: drive the GUI's own Supercode transport against a locally
 * running Supercode server, exactly as the app does.
 *
 * Usage: bun run scripts/probe-supercode-server.ts [channel] [--write]
 *   channel defaults to "local" (a `bun dev` source server); "stable" targets
 *   the installed service.
 *   --write additionally creates a session through the transport, confirms it
 *   is visible on the server, and removes it again.
 *
 * The desktop client never starts a server; this only reads the same
 * registration file the adapter reads.
 */
import { Supercode } from "@supercode/client";
import { createSupercodeTransport } from "../src/integrations/harness/providers/supercode/supercodeTransport";

const args = process.argv.slice(2);
const channel = args.find((value) => !value.startsWith("--")) ?? "local";
const write = args.includes("--write");
const registryPath = `${process.env.HOME}/.local/state/supercode/service-${channel}.json`;

const file = Bun.file(registryPath);
if (!(await file.exists())) {
  console.error(`No service registration at ${registryPath} — start a server first.`);
  process.exit(1);
}

const registration = JSON.parse(await file.text()) as {
  url: string;
  pid: number;
  version: string;
  password: string;
};
const endpoint = { url: registration.url, password: registration.password };
const client = Supercode.make({
  baseUrl: registration.url,
  headers: {
    authorization: `Basic ${Buffer.from(`supercode:${registration.password}`).toString("base64")}`,
  },
});

console.log(`server:      ${registration.url} (pid ${registration.pid}, version ${registration.version})`);

const transport = createSupercodeTransport({ resolveEndpoint: async () => endpoint });
const status = await transport.connect();
console.log(`transport:   ${status}`);

const catalog = await transport.catalog();
console.log(
  `catalog:     ${catalog.providers.length} providers, ${catalog.models.length} models — ${catalog.providers
    .map((provider) => `${provider.id}(${provider.models.length})`)
    .join(", ")}`,
);

const mcp = await client.mcp.list({});
console.log(
  `mcp:         ${(mcp.data ?? []).length} servers — ${(mcp.data ?? [])
    .map((server) => `${server.name}(${server.scope},${server.status?.status})`)
    .join(", ")}`,
);

if (write) {
  const created = await transport.createSession({
    title: "GUI harness probe",
    directory: process.cwd(),
  });
  console.log(`create:      ${created.id}`);

  const listed = await client.session.list({});
  const visible = (listed.data ?? []).some((session) => session.id === created.id);
  console.log(`visible:     ${visible}`);

  await client.session.remove({ sessionID: created.id });
  console.log("cleanup:     session removed");
}

await transport.disconnect();
console.log("probe ok");
