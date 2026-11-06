#!/usr/bin/env python3
"""Transparent PTY bridge for the Rust TUI smoke and screenshot runs.

The Bun harness starts this script, writes keystrokes to its stdin and reads the
terminal's raw output from its stdout. The child runs on a real pty with a fixed
window size, so crossterm sees the same terminal it would in a user's shell.
"""

import fcntl
import os
import pty
import select
import signal
import struct
import subprocess
import sys
import termios


def main() -> int:
    if len(sys.argv) < 4:
        print("usage: pty-bridge.py COLS ROWS COMMAND [ARG...]", file=sys.stderr)
        return 2
    cols = int(sys.argv[1])
    rows = int(sys.argv[2])
    command = sys.argv[3:]

    master, slave = pty.openpty()
    fcntl.ioctl(slave, termios.TIOCSWINSZ, struct.pack("HHHH", rows, cols, 0, 0))
    child = subprocess.Popen(
        command,
        stdin=slave,
        stdout=slave,
        stderr=slave,
        close_fds=True,
        preexec_fn=os.setsid,
    )
    os.close(slave)

    def stop(signum, _frame):
        # A killed harness must not orphan the client or its server: the child
        # leads its own process group, so the whole tree goes with it.
        try:
            os.killpg(child.pid, signal.SIGTERM)
        except ProcessLookupError:
            pass
        sys.exit(128 + signum)

    signal.signal(signal.SIGTERM, stop)

    stdin = sys.stdin.fileno()
    output = sys.stdout.buffer

    def answer(data: bytes) -> None:
        """Stand in for the terminal emulator's query replies."""
        if b"\x1b[6n" in data:
            os.write(master, f"\x1b[{rows};1R".encode())
        if b"\x1b[?u" in data or b"\x1b[c" in data:
            # No progressive enhancement flags, plus primary device attributes.
            os.write(master, b"\x1b[?0u\x1b[?1;2c")

    try:
        while True:
            watch = [master] if stdin < 0 else [master, stdin]
            # A timeout keeps the exit check running even when a leftover
            # grandchild holds the pty open without writing.
            readable, _, _ = select.select(watch, [], [], 0.2)
            if master in readable:
                try:
                    data = os.read(master, 65536)
                except OSError:
                    data = b""
                if not data:
                    break
                answer(data)
                output.write(data)
                output.flush()
            if stdin in readable:
                data = os.read(stdin, 65536)
                if not data:
                    # The harness closed its end; keep the child's output until
                    # it exits rather than sending an early hangup.
                    stdin = -1
                    continue
                os.write(master, data)
            if child.poll() is not None and master not in readable:
                # Drain whatever is left, then report the child's status.
                os.set_blocking(master, False)
                try:
                    while True:
                        data = os.read(master, 65536)
                        if not data:
                            break
                        output.write(data)
                        output.flush()
                except OSError:
                    pass
                break
    finally:
        if child.poll() is None:
            child.terminate()
        code = child.wait()
        # Anything the child left in its process group (a server it failed to
        # stop) dies with the run.
        try:
            os.killpg(child.pid, signal.SIGTERM)
        except (ProcessLookupError, PermissionError):
            pass
        return code


if __name__ == "__main__":
    sys.exit(main())
