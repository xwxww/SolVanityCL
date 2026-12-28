"""Disposable integration tests on a CUDA host. No plaintext wallet files."""
import subprocess, tempfile, sys
from pathlib import Path
from nacl.public import PrivateKey
from nacl.exceptions import CryptoError
from offline import decrypt, unseal

def main():
    exe=Path('target/release/svbench').resolve()
    with tempfile.TemporaryDirectory() as d:
        folder=Path(d)
        recipient=PrivateKey.generate()
        (folder/'recipient.pub').write_bytes(bytes(recipient.public_key))
        def run(pre,suf,*args):
            return subprocess.run([str(exe),sys.argv[1] if len(sys.argv)>1 else '0,1','1','16','128',pre,suf,*args],cwd=d,capture_output=True,text=True,timeout=45)
        assert run('0','-').returncode!=0
        assert run('-','-').returncode!=0
        assert run('1'*45,'-').returncode!=0
        assert run('A','p').returncode==0
        assert not list(folder.glob('*.sealed'))
        # Three combined digits, frequent enough to exercise many simultaneous matches.
        test=run('A','mp','recipient.pub')
        assert test.returncode==0,test.stderr
        files=list(folder.glob('*.sealed'))
        assert len(files)>1
        for file in files:
            assert file.stem.startswith('A') and file.stem.endswith('mp')
            assert file.stat().st_mode & 0o777==0o600
            decrypt(recipient,file)
        try:
            decrypt(PrivateKey.generate(),files[0])
        except CryptoError:
            pass
        else:
            raise AssertionError('unexpected decryption')
        assert run('-','-','--suffix=0000').returncode!=0
        multi=run('-','-','recipient.pub','--collect','--prefix=Abc','--suffix=mp,ump')
        assert multi.returncode==0,multi.stderr
        seen=set()
        for pack in folder.glob('*.svpack'):
            assert (pack.stat().st_mode & 0o777)==0o600
            for row in pack.read_text().splitlines():
                addr,tags,cipher=row.split('\t')
                assert addr not in seen
                seen.add(addr)
                unseal(recipient,addr,bytes.fromhex(cipher))
                if addr.endswith('ump'):
                    assert 'suffix:mp' in tags and 'suffix:ump' in tags
        assert len(seen)>1
        print('validated pack entries:',len(seen))
        print('validated',len(files),'encrypted matches, keypair, address, signature, permissions, wrong key rejection')
if __name__=='__main__':
    main()
