"""Run only on a trusted offline computer. Requires PyNaCl and base58."""
from pathlib import Path
from nacl.public import PrivateKey, SealedBox
from nacl.signing import SigningKey
from base58 import b58encode
import json, os, sys

def save(path, data):
    with os.fdopen(os.open(path, os.O_WRONLY | os.O_CREAT | os.O_EXCL, 0o600), 'wb') as f:
        f.write(data)
        f.flush()
        os.fsync(f.fileno())

def decrypt(private, path):
    return unseal(private,path.stem,path.read_bytes())

def unseal(private,address,ciphertext):
    data=SealedBox(private).decrypt(ciphertext)
    if len(data)!=64:
        raise ValueError("wrong size")
    signer=SigningKey(data[:32])
    pub=bytes(signer.verify_key)
    if pub!=data[32:] or b58encode(pub).decode()!=address:
        raise ValueError("address or public key mismatch")
    signer.verify_key.verify(signer.sign(b'local integrity test'))
    return data

if __name__=='__main__':
    if sys.argv[1:]==['init']:
        private=PrivateKey.generate()
        save('recipient.key',bytes(private))
        save('recipient.pub',bytes(private.public_key))
    elif len(sys.argv)>2 and sys.argv[1]=='open':
        private=PrivateKey(Path('recipient.key').read_bytes())
        for item in sys.argv[2:]:
            path=Path(item)
            if path.suffix == '.svpack':
                with path.open(encoding='ascii') as rows:
                    for row in rows:
                        address,labels,ciphertext=row.rstrip('\n').split('\t')
                        data=unseal(private,address,bytes.fromhex(ciphertext))
                        target=Path(address+'.json')
                        # Never trust a plaintext label or a path supplied by a remote worker.
                        if any(t.startswith("same:") for t in labels.split(",")):
                            if not any(address[:n]==address[-n:] for n in range(4,len(address)//2+1)):
                                raise ValueError("invalid same-ends tag")
                            folder=Path("same-ends")
                            folder.mkdir(mode=0o700,exist_ok=True)
                            if folder.is_symlink():
                                raise ValueError("refusing symlink output directory")
                            target=folder/target
                        save(target,json.dumps(list(data)).encode())
            else:
                data=decrypt(private,path)
                save(path.stem+'.json',json.dumps(list(data)).encode())
    else:
        sys.exit('offline.py init | offline.py open <address>.sealed|hits.svpack ...')
