"""Copies the shared plugin crates from the craft-plugins repository into this app, and writes
`VENDORED` beside each copy: the repository's commit and a digest of the files, which the core's
tests check the copy against (`vendored_tests.rs`), so a change is made there and synced, never
here alone.

    python tools/sync_craft_plugins.py [PATH TO craft-plugins]

The path defaults to ../CraftPlugins/craft-plugins beside this repository's folder, or the
CRAFT_PLUGINS environment variable.
"""

import hashlib
import os
import shutil
import subprocess
import sys

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
# each shared crate, and where its copy lives here
CRATES = [
    ('craft-plugin-sdk', os.path.join('sdk', 'procraft-plugin')),
    ('craft-plugin-host', os.path.join('crates', 'craft-plugin-host')),
]
VENDORED = 'VENDORED'


def files(folder):
    found = []
    for here, dirs, names in os.walk(folder):
        dirs[:] = sorted(d for d in dirs if d != 'target' and not d.startswith('.'))
        for name in sorted(names):
            if not name.startswith('.') and name != VENDORED:
                found.append(os.path.relpath(os.path.join(here, name), folder).replace(os.sep, '/'))
    return sorted(found)


def digest(folder):
    """Each file's path, size and bytes, in order of path (line ends as LF): as the test works it out."""
    sha = hashlib.sha256()
    for path in files(folder):
        with open(os.path.join(folder, path), 'rb') as f:
            data = f.read().replace(b'\r\n', b'\n')
        sha.update(f'{path}\n{len(data)}\n'.encode())
        sha.update(data)
    return sha.hexdigest()


def main():
    shared = sys.argv[1] if len(sys.argv) > 1 else os.environ.get(
        'CRAFT_PLUGINS', os.path.join(os.path.dirname(ROOT), 'CraftPlugins', 'craft-plugins'))
    commit = subprocess.run(['git', 'rev-parse', 'HEAD'], cwd=shared, capture_output=True, text=True,
                            check=True).stdout.strip()
    for name, here in CRATES:
        source, target = os.path.join(shared, name), os.path.join(ROOT, here)
        for path in files(target):
            os.remove(os.path.join(target, path))
        for path in files(source):
            os.makedirs(os.path.dirname(os.path.join(target, path)), exist_ok=True)
            with open(os.path.join(source, path), 'rb') as f:
                data = f.read().replace(b'\r\n', b'\n')
            with open(os.path.join(target, path), 'wb') as f:
                f.write(data)
        # a copy whose files didn't change keeps its note (the commit it came from), so what is
        # built from it (the app's own plugins, from the SDK) is as it was
        made, came_from = digest(target), commit
        noted = os.path.join(target, VENDORED)
        if os.path.isfile(noted):
            with open(noted, encoding='utf-8') as f:
                kept = f.read().split()
            if len(kept) == 4 and kept[1] == name and kept[3] == made:
                came_from = kept[2]
        with open(noted, 'w', encoding='utf-8', newline='\n') as f:
            f.write(f'craft-plugins {name} {came_from} {made}\n')
        print(f'{here}: {name} at {came_from[:9]}, {made[:16]}')


if __name__ == '__main__':
    main()
