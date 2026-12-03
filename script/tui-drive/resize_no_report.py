import errno
import os
import pty
import select
import signal
import sys
import termios
import time
from pathlib import Path
from tempfile import TemporaryDirectory


def read_until(fd, marker, timeout=15):
    end = time.monotonic() + timeout
    data = bytearray()
    while marker not in data:
        if not select.select([fd], [], [], max(0, end - time.monotonic()))[0]:
            raise AssertionError(f"Timed out waiting for {marker!r}: {data[-500:]!r}")
        try:
            part = os.read(fd, 65536)
        except OSError as err:
            if err.errno != errno.EIO:
                raise
            part = b""
        if not part:
            raise AssertionError(f"TUI exited waiting for {marker!r}: {data[-500:]!r}")
        data.extend(part)
    return data


def test_resize(binary, home):
    pid, fd = pty.fork()
    if pid == 0:
        termios.tcsetwinsize(0, (25, 80))
        os.chdir(home)
        os.execve(binary, [binary, "--inline"], {
            "HOME": home, "TERM": "xterm-256color", "TERM_PROGRAM": "Apple_Terminal",
            "PATH": os.environ["PATH"], "LANG": "en_US.UTF-8",
        })
    try:
        read_until(fd, b"\x1b[6n")
        os.write(fd, b"\x1b[4;1R")
        read_until(fd, b"\x1b[?25l")
        termios.tcsetwinsize(fd, (18, 60))
        read_until(fd, b"\x1b[6n")
        fresh_screen = b"\x1b[18;1H" + b"\x1bD" * 18
        output = read_until(fd, fresh_screen)
        before = output.split(fresh_screen)[0]
        assert before in (b"", b"\x1b[?2026h"), before
        os.write(fd, b"resize-alive")
        read_until(fd, b"resize-alive")
    finally:
        os.kill(pid, signal.SIGKILL)
        os.waitpid(pid, 0)
        os.close(fd)


if __name__ == "__main__":
    with TemporaryDirectory() as home:
        config = Path(home, ".plasma", "config.toml")
        config.parent.mkdir()
        config.write_text("model = 'replay/alpha'\n[providers.replay]\nwire = 'openai-chat'\n"
                          "discovery = 'none'\nbase_url = 'http://127.0.0.1:1/v1'\n")
        test_resize(str(Path(sys.argv[1]).resolve()), home)
