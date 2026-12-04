

def plan(req):
    prompt = req.last_user.split("<plasma-state", 1)[0].strip()
    if prompt == "check host mcp":
        if req.k == 0 and "mcp__host__ping" in req.tools:
            return [ops.tool("mcp__host__ping", {})]
        if any("host-fixture-pong" in r for r in req.tool_results):
            return [ops.text("Host MCP passed.")]
        return [ops.text(f"Missing host MCP: {req.tools} {req.tool_results}")]
    if prompt == "check mcp optout":
        present = [name for name in req.tools if name.startswith("mcp__")]
        return [ops.text(f"Unexpected MCP tools: {present}" if present else "MCP optout passed.")]
    if prompt == "check mcp workspace":
        if req.k == 0 and "mcp__smoke__pwd" in req.tools:
            return [ops.tool("mcp__smoke__pwd", {})]
        if any("/workspace" in r for r in req.tool_results):
            return [ops.text("MCP checked workspace.")]
        return [ops.text(f"Missing MCP result: {req.tools} {req.tool_results}")]
    if prompt == "delegate the check":
        if req.k == 0:
            return [ops.tool("agent", {"description": "Check workspace", "prompt": "inspect delegated workspace"})]
        if any("Child saw workspace" in r for r in req.tool_results):
            return [ops.text("Delegation passed.")]
    if prompt == "inspect delegated workspace":
        if req.k == 0:
            return [ops.tool("read", {"path": "new-file"})]
        if any("after resume" in r for r in req.tool_results):
            return [ops.text("Child saw workspace.")]
    if prompt == "change my sandbox" and req.k == 0:
        return [ops.tool("shell", {"command": r'''set -eu
[ "$PWD" = /workspace ]
[ "$(cat note)" = unstaged ]
[ ! -e host-deleted ] && [ ! -e private ] || exit 1
[ -x program ]
[ "$(cat selected)" = included ]
python3 -c 'assert open("binary", "rb").read() == bytes([0,255,1]); open("binary", "wb").write(bytes([0,128,2]))'
printf 'sandbox\n' > note
rm remove-me
chmod -x program
printf 'after resume\n' > new-file
printf 'changed in container\n' '''})]
    if prompt == "read my sandbox" and req.k == 0:
        return [ops.tool("read", {"path": "new-file"})]
    if prompt == "check shell status":
        if req.k == 0:
            return [ops.tool("shell", {"command": "exit 7"})]
        if req.tool_results and "Exit code: 7" in req.tool_results[-1]:
            return [ops.text("Exit status passed.")]
    if prompt == "edit my sandbox":
        if req.k == 0:
            return [ops.tool("read", {"path": "new-file"})]
        if req.k == 1:
            return [ops.tool("edit", {"path": "new-file", "old": "after resume", "new": "edited after resume"})]
        return [ops.text("Edit returned.")]
    if prompt in ("change my sandbox", "read my sandbox"):
        marker, reply = (("changed in container", "Shell check passed.") if prompt == "change my sandbox"
                         else ("after resume", "Resume check passed."))
        if {"shell", "read", "edit", "write", "agent"} - set(req.tools):
            return [ops.text(f"Unexpected tools: {sorted(req.tools)}")]
        if not req.tool_results or marker not in req.tool_results[-1]:
            return [ops.text(f"Tool result did not match: {req.tool_results}")]
        return [ops.text(reply)]
    return None
