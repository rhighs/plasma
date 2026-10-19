# Local extensions

Extensions are directories with a `supercode-extension.json` manifest. They are installed from local paths only. There is no registry, hosting, payment or network fetch.

```json
{
  "id": "acme.demo",
  "name": "Demo",
  "version": "1.0.0",
  "minHost": "2.0.0",
  "main": "index.js",
  "permissions": ["network"]
}
```

Permissions are `fs.read`, `fs.write`, `network`, `shell` and `session`. `main` and theme paths must be relative and stay inside the extension directory.

## Lifecycle

`supercode extension list|install|update|enable|disable|grant|revoke|uninstall` manages `<data>/extensions`.

- Install copies the directory (symlinks are dereferenced) and records a content digest. A new install is disabled and has no grants.
- An extension is `active` only when it is enabled, compatible with the host version, intact against its digest, and holds every permission it declares. Otherwise its status is `disabled`, `needs-grant`, `incompatible` or `corrupt`.
- Grants can only cover declared permissions. An update or rollback drops grants the new manifest no longer declares and never adds any.
- Updates must be newer and are refused for pinned extensions. Rollback restores the previous version.

## Local index

`--index <file>` reads a JSON file of `{ "extensions": [{ "id", "path" }] }`, with paths relative to the file. `list --index` shows what it offers and `install|update <id> --index <file>` installs from it. The id in the index must match the manifest.

## Enforcement boundary

`Extension.authorize(root, host, id, permission)` in `@supercode/plugin/extension` is the check that host services call before acting for an extension. It throws `denied` unless the extension is active and holds the permission. This is an in-process capability check. Nothing loads or runs extension `main` code yet, and there is no OS-level sandbox, so isolating extension code at runtime remains open.
