export async function resolveBinary() {
  return process.env.PLASMA_PTY_BIN || "opencode-pty"
}
