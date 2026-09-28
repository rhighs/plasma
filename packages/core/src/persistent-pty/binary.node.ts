export async function resolveBinary() {
  return process.env.SUPERCODE_PTY_BIN || "opencode-pty"
}
