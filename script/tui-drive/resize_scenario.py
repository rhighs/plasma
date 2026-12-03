import re
import sys


def report(first, last):
    return " ".join(
        f"At station R{i:02d} the observer recorded a steady current"
        f" before closing sample S{i:02d}."
        for i in range(first, last + 1)
    )


def plan(req):
    if req.directive != "survey":
        return None
    if req.k == 0:
        return [
            ops.text(report(1, 8)), ops.hold("spill"),
            ops.text(" " + report(9, 30)), ops.hold("overflow"),
            ops.text("\n\n## Fieldnotes\n\n```text\ncalibrated\n```\n\n"
                     "| Basin | Result |\n|---|---|\n| Northbank | Stable |\n"),
            ops.tool("read", {"path": "gauge.txt"}),
        ]
    read_ok = any("survey calibration" in result for result in req.tool_results)
    return [ops.text("Survey complete." if read_ok else "Missing gauge result.")]


def check(stage, last):
    capture = sys.stdin.read()
    compact = "".join(capture.split())
    expected = re.findall(r"[RS]\d\d", report(1, last))
    actual = re.findall(r"[RS]\d\d", compact)
    if actual != expected:
        sys.exit(f"{stage}: expected {expected}; captured {actual}")
    paragraph = "".join(report(1, last).split())
    if paragraph not in compact:
        sys.exit(f"{stage}: missing or interleaved prose between R01 and S{last:02d}")
    chunks = re.split(r"\n[ \t]*\n", capture)
    if not any(paragraph in "".join(chunk.split()) for chunk in chunks):
        sys.exit(f"{stage}: blank rows inside the paragraph")
    rows = capture.splitlines()
    if len(rows) < 4 or "survey-draft" not in rows[-3]:
        sys.exit(f"{stage}: draft missing from composer")
    if stage == "overflow-wide" and not any(
        len(row.rstrip()) > 68 and re.search(r"R(?:09|1\d|2[0-7])", row) for row in rows
    ):
        sys.exit(f"{stage}: older prose still wraps at the 68-column width")
    body = "".join("".join(rows[:-4]).split())
    for residue in ("survey-draft", "replay/alpha", "alphactx", "\u2502\u203a"):
        if residue in body:
            sys.exit(f"{stage}: found old viewport chrome {residue!r} above composer")
    idle = stage.startswith("idle")
    if body.count("escinterrupt") != (0 if idle else 1):
        sys.exit(f"{stage}: missing or stale stream status")
    if any(re.fullmatch(r"\s*\u256d\u2500+\u256e?\s*|\s*\u2570\u2500+\u256f?\s*", row) for row in rows[:-4]):
        sys.exit(f"{stage}: stale composer border")
    if idle:
        markers = ("Fieldnotes", "calibrated", "Northbank", "Stable", "read1file", "Surveycomplete.")
        for marker in markers:
            if compact.count(marker) != 1:
                sys.exit(f"{stage}: {marker!r} occurs {compact.count(marker)} times")
        if [compact.index(m) for m in markers] != sorted(compact.index(m) for m in markers):
            sys.exit(f"{stage}: markdown, tool and final reply out of order")


if __name__ == "__main__":
    check(sys.argv[1], int(sys.argv[2]))
