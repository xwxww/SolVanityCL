"""Unmodified SolVanityCL Searcher, synchronized fixed-time runs, no wallet output."""
import multiprocessing as mp, time, sys
from core.config import HostSetting
from core.utils.helpers import load_kernel_source
from core.searcher import Searcher
import pyopencl as cl

def worker(rank,devices,gate,q,seconds,pattern):
    source=load_kernel_source((),(pattern,),True)
    settings=HostSetting(source,24)
    settings.key32[:]=bytes([devices[rank]+1])*29+bytes(3)
    s=Searcher(source,rank,settings,(0,devices))
    cl.enqueue_copy(s.command_queue,s.memobj_output,bytearray(33)).wait()
    for _ in range(3): s.find(False)
    gate.wait(timeout=120)
    start=time.monotonic()
    from core.utils.crypto import get_public_key_from_private_bytes
    n=hits=0
    while time.monotonic()-start<seconds:
        result=s.find(False)
        if result[0] and get_public_key_from_private_bytes(bytes(result[1:])).endswith(pattern): hits+=1
        n+=2**24//len(devices)
    q.put((devices[rank],n,start,time.monotonic(),hits))
if __name__=='__main__':
    mp.set_start_method('spawn')
    for devices in ([[0]] if sys.argv[3:]==['single'] else [[0,1]] if len(sys.argv)>3 else [[0],[1],[0,1]]):
        q=mp.Queue()
        gate=mp.Barrier(len(devices))
        ps=[mp.Process(target=worker,args=(i,devices,gate,q,float(sys.argv[1]),sys.argv[2])) for i in range(len(devices))]
        for p in ps:p.start()
        for p in ps:
            p.join(180)
            assert p.exitcode==0
        rows=[q.get() for _ in ps]
        print('baseline',[(i,round(n/(b-a)/1e6,3)) for i,n,a,b,h in rows], 'aggregate MH/s',round(sum(x[1] for x in rows)/(max(x[3] for x in rows)-min(x[2] for x in rows))/1e6,3), "verified hits", sum(x[4] for x in rows),flush=True)
