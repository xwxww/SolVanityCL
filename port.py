"""Generate the CUDA-compatible part of SolVanityCL 697719a, GPLv3."""
from pathlib import Path
import re,sys
src=Path('core/opencl/kernel.cl').read_text()
src=src[src.index('typedef int32_t fe'):src.index('__kernel void generate_pubkey')]
src=src[:src.index('// DO NOT EDIT')]+src[src.index('/*\nr = p + q'):]
src=src.replace('__generic ','').replace('constant ge_precomp base','__constant__ ge_precomp base').replace('constant ','const ')
src=src.replace('inline __attribute__((always_inline))','__device__ __forceinline__')
for fn in ['sha512','ge_scalarmult_base']:
    src=src.replace('void '+fn+'(', '__device__ __forceinline__ void '+fn+'(')
src=src.replace('as_uint(((uchar4*)in)[i].wzyx)','read_be(in+4*i)')
for i in [0,1]:
    src=src.replace(f'as_uint(((uchar4 *)out)[{i}].wzyx)', f'read_be(out+{4*i})')
src=src.replace('clz(', '__clz(')
# Avoid expanding both 32-round point loops into large instruction streams.
src=src.replace('  for (i = 1; i < 64; i += 2)', '  #pragma unroll 1\n  for (i = 1; i < 64; i += 2)').replace('  for (i = 0; i < 64; i += 2)', '  #pragma unroll 1\n  for (i = 0; i < 64; i += 2)')
Path(sys.argv[1]).write_text(src)
