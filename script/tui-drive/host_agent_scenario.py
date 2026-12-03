def plan(req):
    prompt = req.last_user.split("<plasma-state", 1)[0].strip()
    host = {"finish delegation": "finish", "interrupt delegation": "interrupt"}
    child = {"check workspace and finish": "finish", "check workspace and interrupt": "interrupt"}
    result = req.tool_results[-1] if req.tool_results else ""
    cwd = ops.tool("shell", {"command": 'test "$(pwd -P)" = "$(cat host-only)" && echo parent-cwd-ok'})
    if prompt in host:
        if req.k == 0:
            return [cwd]
        if req.k == 1 and "parent-cwd-ok" in result:
            return [ops.tool("agent", {"description": "Check empty workspace", "isolation": "docker",
                                       "prompt": "check workspace and " + host[prompt]})]
        if req.k == 2 and "Child completed workspace check." in result:
            return [cwd]
        if req.k == 3 and "parent-cwd-ok" in result:
            return [ops.text("Host received child result.")]
    elif prompt in child:
        if req.k == 0:
            return [ops.tool("shell", {"command": 'test "$(pwd -P)" = /workspace && test -z "$(ls -A)" && echo empty-workspace-ok'})]
        if req.k == 1 and "empty-workspace-ok" in result:
            return [ops.tool("write", {"path": "child-only", "content": child[prompt]})]
        if req.k == 2:
            return [ops.hold(child[prompt]), ops.text("Child completed workspace check.")]
    elif prompt == "check host after interrupt":
        if req.k == 0:
            return [cwd]
        if req.k == 1 and "parent-cwd-ok" in result:
            return [ops.text("Host ready after interrupt.")]
    return [ops.text(f"Unexpected replay step {req.k} for {prompt!r}: {result}")]
