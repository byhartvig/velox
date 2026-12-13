"""Fresh-profile test with an ephemeral loopback model. No real API key needed."""
import json
import os
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
import tempfile
import threading
import time
from check_browser_flows import browser, wait_for


def check(root):
    prompts = []

    class Model(BaseHTTPRequestHandler):
        def do_GET(self):
            assert self.path == '/v1/models'
            self.reply({'data': [{'id': 'fixture-model'}]})

        def do_POST(self):
            assert self.headers.get('Authorization') == 'Bearer velox-test-key-no-value'
            assert self.path == '/v1/chat/completions'
            body = json.loads(self.rfile.read(int(self.headers['content-length'])))
            assert body['model'] in ('fixture-model','alt/model:1')
            prompts.append(body['messages'][0]['content'])
            self.reply({'choices': [{'message': {'content': 'Fixture response'}}]})

        def reply(self, body):
            self.send_response(200)
            self.send_header('Content-Type', 'application/json')
            self.end_headers()
            self.wfile.write(json.dumps(body).encode())

    with ThreadingHTTPServer(('127.0.0.1', 0), Model) as server:
        threading.Thread(target=server.serve_forever, daemon=True).start()
        with browser(root) as call:
            def js(script):
                return call('eval_js', script=script)

            def shot(name):
                if os.environ.get('VELOX_TEST_SHOTS'):
                    call('capture_screenshot',output_path=str(Path(os.environ['VELOX_TEST_SHOTS']) / (name+'.png')))

            def click(label):
                js(f"""[...document.querySelectorAll('button')].find(x=>x.textContent.trim()==={json.dumps(label)}).click()""")
                time.sleep(.25)

            wait_for(lambda: 'Welcome to Velox' in js('document.body.innerText'))
            shot('welcome')
            click('Choose providers')
            shot('hub')
            js('document.getElementById("connect-custom").click()')
            js(f'document.getElementById("provider-endpoint").value="http://127.0.0.1:{server.server_port}/v1"')
            js("document.getElementById('provider-key').value='velox-test-key-no-value'")
            click('Load models')
            wait_for(lambda: js('document.getElementById("provider-model").value') == 'fixture-model')
            click('Test')
            wait_for(lambda: js('document.getElementById("provider-status").textContent') == 'Connection verified')
            js("document.querySelector('.provider-form').scrollIntoView({block:'center'})")
            time.sleep(.25)
            shot('provider')
            js("document.getElementById('provider-additional').value='alt/model:1'")
            click('Save')
            wait_for(lambda: 'fixture-model' in (root/'config.toml').read_text())
            assert 'velox-test-key-no-value' not in (root/'config.toml').read_text()
            result = call('ask_ai',cli_id='api-custom',prompt='A "quoted" request\nwith a backslash \\')
            assert result['output'] == 'Fixture response'
            assert prompts == ['Reply with OK.', 'A "quoted" request\nwith a backslash \\'], prompts

        with browser(root) as call:
            result = call('ask_ai',cli_id='api-custom:alt/model:1',prompt='After restart')
            assert result['output'] == 'Fixture response'
            call('run_command',command='settings')
            time.sleep(.5)
            js("go('ai')")
            js('document.getElementById("connect-custom").click()')
            click('Disconnect')
            click('Confirm disconnect')
            wait_for(lambda: 'fixture-model' not in (root/'config.toml').read_text())
        server.shutdown()
        print('Welcome, model discovery, test, save, prompt, restart and disconnect passed.')


if __name__ == '__main__':
    with tempfile.TemporaryDirectory(dir='/tmp') as tmp:
        check(Path(tmp))
