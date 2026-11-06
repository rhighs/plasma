// The build picks glibc or musl on Linux itself; this only screens out hosts it cannot build on.
const targets = ["darwin-arm64", "darwin-x64", "linux-x64", "linux-arm64", "win32-x64"] as const
const target = `${process.platform}-${process.arch}`

if (!targets.some((supported) => supported === target)) {
  console.log(`Skipping the native CLI build check on unsupported host target ${target}`)
  process.exit(0)
}

const build = Bun.spawn(["bun", "run", "build"], {
  cwd: "packages/cli",
  stdout: "inherit",
  stderr: "inherit",
})
process.exit(await build.exited)
