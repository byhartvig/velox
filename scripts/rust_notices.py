"""Write dependency notices from the exact Cargo registry sources used for this Mac."""
import collections
import json
from pathlib import Path
import subprocess
import sys


def notices():
    host = next(line.split()[1] for line in subprocess.check_output(
        ['rustc', '-vV'], text=True).splitlines() if line.startswith('host:'))
    metadata = json.loads(subprocess.check_output([
        'cargo', 'metadata', '--locked', '--offline', '--format-version', '1',
        '--filter-platform', host]))
    grouped = collections.defaultdict(list)
    for package in metadata['packages']:
        if package['id'] in metadata['workspace_members']:
            continue
        name = package['name']
        root = Path(package['manifest_path']).parent
        files = [root / n for n in ('LICENSE-MIT', 'LICENSE-UNICODE', 'LICENSE', 'LICENSE.txt', 'LICENSE.md', 'COPYING')]
        texts = [f.read_text().strip() for f in files if f.is_file()]
        if not texts and (name in ('block2', 'dispatch2', 'objc2') or name.startswith('objc2-')):
            texts = [Path('docs/objc2-LICENSE.txt').read_text().strip()]
        if not texts or not package['license']:
            raise SystemExit(f'Review missing license for {name}')
        grouped['\n\n'.join(texts)].append(f"{name} {package['version']} ({package['license']})")
    for body, packages in grouped.items():
        yield '\n'.join(sorted(packages)) + '\n\n' + body


if __name__ == '__main__':
    Path(sys.argv[1]).write_text('\n\n-----\n\n'.join(notices()) + '\n')
