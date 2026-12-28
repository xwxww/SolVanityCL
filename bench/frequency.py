"""Ephemeral integration test for encrypted positional-independent character counts."""
from pathlib import Path
import subprocess
import sys
import tempfile
from collections import Counter
sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
from offline import PrivateKey, unseal

exe = Path("target/release/svbench").resolve()
with tempfile.TemporaryDirectory() as tmp:
    key = PrivateKey.generate()
    folder = Path(tmp)
    (folder/"recipient.pub").write_bytes(bytes(key.public_key))
    p = subprocess.run([str(exe), "0", "2", "19", "256", "-", "-", "recipient.pub",
                        "--count=10", "--count=m:8"], cwd=tmp, text=True,
                       capture_output=True, timeout=60, check=True)
    checked = 0
    for pack in folder.glob("*.svpack"):
        for row in pack.read_text().splitlines():
            addr, tags, ciphertext = row.split("\t")
            expected = {f"count:{ch}x{n}" for ch, n in Counter(addr).items()
                        if n >= (8 if ch == "m" else 10)}
            assert expected and expected == set(tags.split(","))
            unseal(key, addr, bytes.fromhex(ciphertext))
            checked += 1
    assert checked and f"saved (including warmup): {checked}\n" in p.stdout
    print("verified frequency matches", checked)
