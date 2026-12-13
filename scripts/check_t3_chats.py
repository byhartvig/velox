"""macOS smoke test for the native T3 switcher with an isolated local profile."""
import sqlite3
import tempfile
import threading
import time
from http.server import ThreadingHTTPServer
from pathlib import Path

import bench_tab_switch as bench


class Chats(bench.Fixture):
    def do_GET(self):
        if self.path.startswith('/velocity-fixture/'):
            self.server.loads.append(self.path)
            self.reply('text/html', """<title>Chat fixture</title><textarea></textarea>
                <script>
                const draft = document.querySelector('textarea');
                draft.value = 'unsent';
                window.addEventListener('keydown', e => {
                    if (e.key === 'x' && draft.value === 'unsent')
                        fetch('/draft' + location.pathname);
                });
                </script>""")
        elif self.path.startswith('/draft/'):
            self.server.drafts.append(self.path)
            self.reply('text/plain', 'ok')
        else:
            super().do_GET()


def check():
    binary = Path(__file__).resolve().parents[1] / 'target/release/velox-browser'
    with tempfile.TemporaryDirectory(dir='/tmp') as tmp, ThreadingHTTPServer(('127.0.0.1', 0), Chats) as server:
        server.loads, server.drafts = [], []
        threading.Thread(target=server.serve_forever, daemon=True).start()
        directory = Path(tmp)
        bench.profile(directory, server.server_port)
        keys = bench.Keyboard()

        def pins():
            with sqlite3.connect(directory / 'velox.sqlite') as db:
                return db.execute('SELECT title FROM t3_thread_pins ORDER BY id').fetchall()

        with bench.launch(str(binary), directory):
            pid = bench.rpc(directory, 'status')['pid']

            def key(code, flags=0):
                keys.key(pid, code, flags)
                time.sleep(0.45)

            def find():
                key(40, keys.COMMAND | keys.OPTION)
                time.sleep(0.35)

            time.sleep(2)
            find()
            key(36, keys.OPTION)
            key(125)  # Down
            key(36, keys.OPTION)
            assert pins() == [('Agent 0',), ('Agent 1',)], pins()
            key(36)  # Open highlighted chat
            time.sleep(0.7)
            find()
            key(36)
            find()
            key(18)  # Filter to Agent 1
            key(36)
            key(7)  # X goes to the restored view
            assert server.loads == ['/velocity-fixture/bench-1', '/velocity-fixture/bench-0'], server.loads
            assert server.drafts == ['/draft/velocity-fixture/bench-1'], server.drafts
            find()
            key(18)
            key(36, keys.OPTION)
            assert pins() == [('Agent 0',)], pins()
            assert len(server.loads) == 2, server.loads
        server.shutdown()
    print('T3 search, pin, switch, restore and unpin passed')


if __name__ == '__main__':
    check()
