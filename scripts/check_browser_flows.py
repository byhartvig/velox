#!/usr/bin/env python3
"""Exercise the native macOS build in a temporary Velox data directory.

Run after cargo build --release. Only the child process is stopped. The default
WebKit store can still share logins, so this test does not export screenshots.
"""
import json
import os
from pathlib import Path
import socket
import subprocess
import tempfile
import time
from contextlib import contextmanager

BINARY = Path(__file__).resolve().parents[1] / 'target/release/velox-browser'


def wait_for(predicate):
    for _ in range(100):
        if predicate():
            return
        time.sleep(0.1)
    raise AssertionError(f"Timed out waiting for {predicate}")


@contextmanager
def browser(root):
    endpoint = root / 'ipc.sock'
    endpoint.unlink(missing_ok=True)
    child = subprocess.Popen([BINARY], env=dict(os.environ, VELOX_DEVELOPER_IPC="1", VELOX_DATA_DIR=str(root)))

    def call(cmd, **args):
        with socket.socket(socket.AF_UNIX) as client:
            client.settimeout(8)
            client.connect(str(endpoint))
            client.sendall((json.dumps(dict(cmd=cmd, **args)) + '\n').encode())
            result = json.loads(client.makefile().readline())
            assert result['ok'], result
            return result.get('data')

    try:
        wait_for(lambda: (endpoint.is_socket() and (root / 'agent.sock').is_socket())
                 or child.poll() is not None)
        assert child.poll() is None, "Browser exited at startup"
        time.sleep(1.5)
        yield call
    finally:
        if child.poll() is None:
            child.terminate()
            child.wait(timeout=8)


def check_agent(root, existing):
    binary = BINARY.with_name("VeloxBrowserMCP")
    with subprocess.Popen([binary], stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                          text=True, env=dict(os.environ, VELOX_DATA_DIR=str(root))) as agent:
        def rpc(method, **params):
            request = dict(jsonrpc="2.0", id=1, method=method, params=params)
            agent.stdin.write(json.dumps(request) + "\n")
            agent.stdin.flush()
            return json.loads(agent.stdout.readline())['result']

        def tool(name, **args):
            return rpc('tools/call', name=name, arguments=args)

        try:
            rpc('initialize', protocolVersion='2025-06-18')
            result = tool('list_tabs')
            assert not result.get('isError'), result
            assert json.loads(result['content'][0]['text']) == []
            assert tool('read', tab_id=existing)['isError']
            result = tool('open_tab', url='about:blank')
            tab = json.loads(result['content'][0]['text'])['tab_id']
            assert tab not in (root / 'layouts.json').read_text()
            assert not tool('close_tab', tab_id=tab).get('isError')
        finally:
            agent.stdin.close()


def check(root):
    def command(name):
        call('run_command', command=name)
        time.sleep(0.4)

    def js(script):
        return call('eval_js', script=script)

    def layout():
        return json.loads((root / 'layouts.json').read_text())['default']

    with browser(root) as call:
        check_agent(root, call('list_tabs')[0]['id'])
        count = len(call('list_tabs'))
        command('private')
        command('private')
        assert len(call('list_tabs')) == count + 2
        assert 'private' not in json.loads((root / 'layouts.json').read_text())
        command('end-private')
        assert len(call('list_tabs')) == count
        command('later-list')
        wait_for(lambda: 'Favorites' in js('document.body.innerText'))
        js('document.querySelector("#sections button:nth-child(2)").click()')
        assert 'Import HTML' in js('document.body.innerText')
        js("""post({kind:'import-favorites', items:[
            {url:'https://example.test/one',title:'Smoke test',folder:'Design'},
            {url:'https://example.test/one',title:'Duplicate'},
            {url:'javascript:alert(1)',title:'Invalid'}
        ]})""")
        wait_for(lambda: js('document.querySelectorAll(".library-row").length') == 1)
        assert 'Design' in js('document.body.innerText')
        command('brief')
        wait_for(lambda: 'Customize start page' in js('document.body.innerText'))
        js('document.getElementById("earlier-later").click()')
        wait_for(lambda: (root / 'widgets.json').exists())
        assert json.loads((root / 'widgets.json').read_text())[-2:] == ['later', 'usage']
        js('document.getElementById("hide-all").click()')
        wait_for(lambda: js('document.getElementById("widgets").childElementCount') == 0)
        assert json.loads((root / 'widgets.json').read_text()) == []
        command('split')
        pair = layout()['pair']
        assert pair and len(set(pair)) == 2

    with browser(root) as call:
        assert layout()['pair'] == pair
        assert all(any(tab['id'] == member for tab in call('list_tabs')) for member in pair)
        command('unsplit')
        assert layout()['pair'] is None
        command('move-window')
        command('new-window-tab')
        groups = json.loads((root / 'windows.json').read_text())
        assert len(groups) == 1 and len(groups[0]) == 2, groups
        time.sleep(2)
        assert all(any(tab['id'] == member for tab in call('list_tabs')) for member in groups[0])

    with browser(root) as call:
        assert json.loads((root / 'windows.json').read_text()) == groups
        for member in groups[0]:
            call('activate_tab', tab_id=member)
        command('settings')
        wait_for(lambda: 'Workspaces' in js('document.body.innerText'))
        print('Private browsing, Library, widgets, split recovery and window smoke checks passed.')


if __name__ == '__main__':
    with tempfile.TemporaryDirectory(prefix='vx-check-', dir='/tmp') as tmp:
        check(Path(tmp))
