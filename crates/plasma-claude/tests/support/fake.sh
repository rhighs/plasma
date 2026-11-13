#!/bin/sh
case "$FAKE_MODE" in
  args)
    [ "$1" = '--print' ] && [ "$2" = '--output-format' ] && [ "$3" = 'stream-json' ] &&
    [ "$4" = '--verbose' ] && [ "$5" = '--include-partial-messages' ] &&
    [ "$6" = '--permission-prompts' ] && [ "$7" = 'none' ] &&
    [ "$8" = '--model' ] && [ "$9" = 'model' ] &&
    [ "${10}" = '--resume' ] && [ "${11}" = 'session' ] &&
    [ "${12}" = '--system-prompt' ] && [ "${13}" = 'system' ] &&
    [ "${14}" = '--tools' ] && [ "${15}" = '' ] &&
    [ "${16}" = '--mcp-config' ] && [ "${17}" = '{"mcpServers":{}}' ] &&
    [ "${18}" = '--allowed-tools' ] && [ "${19}" = 'mcp__plasma__read' ] || exit 9
    printf '%s\n' '{"type":"result","is_error":false}'
    ;;
  hang)
    printf '%s\n' '{"type":"system","subtype":"init"}'
    exec sleep 60
    ;;
  invalid)
    printf '%s\n' 'not-json'
    ;;
  missing)
    printf '%s\n' '{"type":"system"}'
    ;;
  fail)
    printf 'fixture failure\n' >&2
    exit 7
    ;;
  *)
    prompt=$(cat)
    [ "$prompt" = "hello fixture" ] || exit 8
    printf '%s\n' '{"type":"system","subtype":"init","session_id":"session-1"}'
    printf '%s\n' '{"type":"stream_event","event":{"type":"content_block_delta","delta":{"type":"text_delta","text":"hello"}}}'
    printf '%s\n' '{"type":"assistant","message":{"content":[{"type":"tool_use","id":"tool-1","name":"example","input":{"x":1}}]}}'
    printf '%s\n' '{"type":"user","message":{"content":[{"type":"tool_result","tool_use_id":"tool-1","content":"ok"}]}}'
    printf '%s\n' '{"type":"future_event","extra":true}'
    printf '%s\n' '{"type":"result","subtype":"success","is_error":false,"result":"done"}'
    ;;
esac
