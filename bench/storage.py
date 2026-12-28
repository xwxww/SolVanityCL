"""Measure encrypted output with a temporary recipient and verify the shared cap."""
import os
from pathlib import Path
import subprocess
import sys
import tempfile
from nacl.public import PrivateKey

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
from offline import unseal

exe = Path('target/release/svbench').resolve()
for mode, seconds, limit in [('cap', 5, 1), ('full', 5, 512), ('rare', 10, 512)]:
    with tempfile.TemporaryDirectory() as tmp:
        folder = Path(tmp)
        key = PrivateKey.generate()
        (folder/'test.pub').write_bytes(bytes(key.public_key))
        args = [str(exe), '0', str(seconds), '21', '256', '-', '-', 'test.pub', '--collect']
        if mode == 'rare':
            args.append('--save-rare')
        p = subprocess.run(args, cwd=tmp, text=True, capture_output=True, timeout=60,
                           env=dict(os.environ, SV_MAX_MIB=str(limit)))
        assert p.returncode == (2 if mode == 'cap' else 0), p.stderr
        files = list(folder.glob('*.svpack'))
        size = sum(f.stat().st_size for f in files)
        assert 0 < size <= limit * 1048576
        rows = 0
        for f in files:
            for line in f.read_text().splitlines():
                addr, labels, cipher = line.split('\t')
                if mode != 'full' or rows < 20:
                    unseal(key, addr, bytes.fromhex(cipher))
                rows += 1
        assert f'saved (including warmup): {rows}\n' in p.stdout
        print(mode, rows, size, p.stdout.splitlines()[-1], flush=True)
