# Releasing Supercode GUI

The root [gui-release workflow](../../../.github/workflows/gui-release.yml) builds and publishes the desktop application. It runs on `gui-vX.Y.Z` tags or by manually selecting an existing GUI tag. This prefix keeps desktop releases separate from the CLI and remote-client `v*` workflows.

## Release matrix

| Platform | Runner | Packages |
| --- | --- | --- |
| Windows x64 | Windows Server 2022 | NSIS setup `.exe`, portable `.zip` |
| macOS Apple Silicon | macOS 15 arm64 | `.dmg`, `.app.tar.gz` |
| macOS Intel | macOS 15 Intel | `.dmg`, `.app.tar.gz` |
| Ubuntu / Debian x64 | Ubuntu 22.04 | `.deb`, host-WebKitGTK `.AppImage` |
| Fedora / Enterprise Linux 10 x64 | AlmaLinux 10 container | `.rpm` |

Every job checks out the same release tag. Lint, workspace types, and GUI tests gate the builds. Native tests run on Windows, macOS, and Ubuntu. macOS artifacts are checked for the expected architecture and ad-hoc signature; Linux jobs verify the AppImage layout and RPM installation. All platform builds must succeed before publication.

Release files include the original MIT license, third-party notice, and `SHA256SUMS`. Windows packages are unsigned, macOS packages are ad-hoc signed without notarization, and automatic updater feeds are disabled. The workflow publishes these initial desktop builds as previews.

## Publish a new version

GitHub Actions must be enabled for this repository by its organization, with permission to use the pinned actions in the workflow. Publication uses the workflow's repository-scoped `GITHUB_TOKEN` with `contents: write`; no personal token or upstream hosting credentials are stored in the repository.

From the repository root, choose the next GUI version:

```sh
bun run --cwd packages/gui set-version 2.0.19
bun run --cwd packages/gui release:check gui-v2.0.19
```

The version command updates the GUI package, Tauri config, Cargo workspace/lockfile, and the root Bun lockfile. Update `packages/gui/CHANGELOG.md` and `packages/gui/docs/release-notes.md`, run `bun run check`, review the diff, and commit the release changes. Push the reviewed commit to `main`, then tag that exact commit:

```sh
git push origin main
git tag -a gui-v2.0.19 -m "Supercode GUI 2.0.19"
git push origin gui-v2.0.19
gh run list --workflow gui-release.yml
```

To rebuild an existing tag, use the workflow's Run workflow button or:

```sh
gh workflow run gui-release.yml -f tag=gui-v2.0.19
```

The publish job creates a draft only after all platform builds succeed, uploads packages and checksums, then publishes it. A rerun replaces artifacts for the same tag. Do not move a published release tag to another commit.

## Release and rollback checks

After `build:linux`, run `bun run --cwd packages/gui verify:appimage` (optionally with an AppImage path) to fail on bundled shared libraries, the linuxdeploy GTK hook, or missing notices. The publish job runs `release:verify` on the assembled files: every platform package must be present and `SHA256SUMS` must match each file exactly.

Before redeploying an earlier build, run `bun run --cwd packages/gui release:rollback <ref>`: it requires a commit that is a proper ancestor of the current one with matching package, Cargo and Tauri versions. Launching the AppImage on Wayland and X11 hosts with WebKitGTK, signing, and the Coolify backup, restore and previous-SHA drills in [deployment](../../../docs/deployment.md) remain manual gates that need owner-held hosts and credentials.

## Local packaging checks

Build the native package first, then stage its release files:

```sh
bun run --cwd packages/gui build:windows
bun run --cwd packages/gui release:stage windows-x64
```

Other staging targets are `macos-arm64`, `macos-x64`, `linux-x64`, and `linux-rpm`. Files are placed in the ignored `packages/gui/release-artifacts/` directory. Use a clean build directory for a new version; staging rejects multiple packages matching a platform's expected filename pattern.
