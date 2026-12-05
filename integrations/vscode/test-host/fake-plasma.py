#!/usr/bin/python3
import json
import os
import sys
from pathlib import Path

run = Path(os.environ['PLASMA_TEST_RUN'])
assert Path.cwd() == run / 'workspace'
assert sys.argv[1:] == ['acp', '--dir', str(Path.cwd())]
sid = 'smoke-session'


def send(**fields):
    print(json.dumps(dict(jsonrpc='2.0', **fields)), flush=True)


def update(**fields):
    send(method='session/update', params=dict(sessionId=sid, update=fields))


for line in sys.stdin:
    request = json.loads(line)
    method = request['method']
    params = request.get('params', {})
    with (run / 'events').open('a') as log:
        print(method, file=log)
    if method == 'initialize':
        send(id=request['id'], result=dict(protocolVersion=2))
    elif method == 'session/new':
        assert params['cwd'] == str(Path.cwd())
        assert params['mcpServers'] == []
        send(id=request['id'], result=dict(sessionId=sid))
    elif method == 'session/prompt':
        assert params['sessionId'] == sid
        assert 'unsaved value' in params['prompt'][0]['text']
        assert 'No live editor tools are connected' in params['prompt'][0]['text']
        send(id=request['id'], result={})
        for chunk in ('Deterministic ', 'smoke reply.'):
            update(sessionUpdate='agent_message_chunk', content=dict(type='text', text=chunk))
        update(sessionUpdate='state_update', state='idle', stopReason='end_turn')
    elif method in ('session/close', 'session/delete'):
        send(id=request['id'], result={})
    elif 'id' in request:
        send(id=request['id'], error=dict(code=-32601, message='Unexpected fixture method: ' + method))
