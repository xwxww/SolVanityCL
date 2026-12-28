// Adapted from vanity_keypair.cu (Apache-2.0, see vendor/vanity).
// Each thread consumes separate host-generated seeds, never a seed chain.
#ifndef ITEMS
#define ITEMS 8
#endif
static_assert(ITEMS>0 && (ITEMS & (ITEMS-1))==0 && ITEMS<=64);
__global__ void search(const uchar *seeds, unsigned n, SearchFilter filter, Results *hits,
                       const ge8_comb_table *table) {
    const unsigned lane = blockIdx.x*blockDim.x+threadIdx.x;
    const unsigned stride = n/ITEMS;
    if(lane>=stride) return;
    ge8_p3 points[ITEMS];
    fe8 product[ITEMS], inv;
    #pragma unroll 1
    for (int j=0;j<ITEMS;j++) {
        const uchar *p=seeds+size_t(lane+j*stride)*32;
        uint64_t input[4], unused[4];
        uint32_t scalar[8];
        #pragma unroll
        for(int k=0;k<4;k++) input[k]=(uint64_t(read_be(p+8*k))<<32)|read_be(p+8*k+4);
        sha512_32_fast(input,scalar,unused);
        ge8_p3 point;
        ge8_scalarmult_base_comb(&point,scalar,table);
        points[j]=point;
        if(j) fe8_mul(product[j],product[j-1],point.Z);
        else fe8_copy(product[j],point.Z);
    }
    fe8_invert(inv,product[ITEMS-1]);
    #pragma unroll 1
    for(int j=ITEMS-1;j>=0;--j) {
        fe8 zi,x,y;
        if(j) {
            fe8_mul(zi,inv,product[j-1]);
            fe8_mul(inv,inv,points[j].Z);
        } else fe8_copy(zi,inv);
        fe8_mul(x,points[j].X,zi);
        fe8_mul(y,points[j].Y,zi);
        uint32_t words[8];
        fe8_canon(words,y);
        words[7]|=fe8_is_odd(x)<<31;
        check_address(reinterpret_cast<uchar*>(words),lane+j*stride,filter,hits);
    }
}
