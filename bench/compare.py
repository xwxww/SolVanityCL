"""Measure GPU + validation + optional encrypted output. Test artifacts are ephemeral."""
from pathlib import Path
import subprocess, sys, tempfile
from nacl.public import PrivateKey

exe = Path('target/release/svbench').resolve()
with tempfile.TemporaryDirectory() as tmp:
    folder=Path(tmp)
    key=PrivateKey.generate()
    (folder/'test.pub').write_bytes(bytes(key.public_key))
    for label,flags in [
        ('pump',['-','pump']),
        ('repeats',['-','-','--repeat=4']),
        ('dictionary',['-','-','--collect']),
        ('encrypted',['-','-','test.pub','--collect'])
    ]:
        proc=subprocess.run([str(exe),'0',sys.argv[1],'21','256',*flags],cwd=tmp,check=True,text=True,capture_output=True)
        print(label,proc.stdout.splitlines()[-1],flush=True)
        if label=='encrypted':
            files=list(folder.glob('*.svpack'))
            print('bytes including warmup',sum(p.stat().st_size for p in files),flush=True)
