// GPL-3.0-only. CUDA adapter to the bundled SolVanityCL primitives.
#include <cuda_runtime.h>
#include <stdint.h>
#include <string.h>
using uchar = unsigned char;
__device__ __forceinline__ unsigned read_be(const uchar *p) {
    return (unsigned(p[0])<<24)|(unsigned(p[1])<<16)|(unsigned(p[2])<<8)|p[3];
}
#ifdef USE_COMB
#include "../vendor/vanity/fe8.cuh"
#endif
#include "port.cuh"

struct Patterns { uchar prefix[44], suffix[44]; unsigned plen, slen, same; };
struct Filter : Patterns { uchar counts[60]; };
struct SearchFilter : Patterns { const uchar *counts; const unsigned *nodes; unsigned repeat; const unsigned *bitmap; };
struct Results { unsigned count; uchar sample[32]; unsigned idx[65536]; };
struct State {
    cudaStream_t stream{},copy{};
    uchar *device{}, *host[3]{};
    unsigned *nodes{}, *bitmap{};
    unsigned repeat{};
    uchar *counts{}, cached[60]{};
    Results *hits{};
    size_t bytes{};
#ifdef USE_COMB
    ge8_comb_table *table{};
    ge8_niels *temp{};
#endif
};
// Reject mismatched trailing digits before full Base58 conversion. A 32-byte
// Base58 address always has at least 32 digits, including leading ones.
// Coefficients are (2^32)^(7-j) mod 58^5. The dot product fits uint64_t.
__device__ __forceinline__ unsigned tail_value(const uchar *p) {
    constexpr unsigned weights[8]={379377856,153715680,289024608,21339008,357132832,410450016,356826688,1};
    uint64_t v=0;
    #pragma unroll
    for(int i=0;i<8;++i) v+=uint64_t(read_be(p+4*i))*weights[i];
    return v%656356768ULL;
}
__device__ __forceinline__ bool tail_ok(const uchar *p, const Patterns& f) {
    unsigned tail=tail_value(p);
    #pragma unroll
    for(unsigned i=0;i<5;++i) {
        if (i>=f.slen) break;
        if (tail%58!=f.suffix[f.slen-i-1]) return false;
        tail/=58;
    }
    return true;
}
__device__ bool match_side(const uchar *digits,int len,int dir,const SearchFilter &f) {
    if(f.repeat && f.repeat<=unsigned(len)){
        unsigned j=1;
        while(j<f.repeat && digits[int(j)*dir]==digits[0]) ++j;
        if(j==f.repeat) return true;
    }
    unsigned at=dir==1 ? 0 : 1;
    for(int j=0;j<len;j++){
        at=f.nodes[at*59+digits[j*dir]];
        if(!at) return false;
        if(f.nodes[at*59+58]) return true;
    }
    return false;
}
// Same quantized Arial advances as rules.rs. The GPU sees numeric Base58 digits.
__device__ static const uchar widths[58]={22,22,22,22,22,22,22,22,22,27,27,29,29,27,24,31,29,20,27,22,33,29,27,31,29,27,24,29,27,38,27,27,24,22,22,20,22,22,11,22,22,9,9,20,33,22,22,22,22,13,20,11,22,20,29,20,20,20};
__device__ __noinline__ bool extra_match(const uchar *digits,unsigned len,const uchar *limits) {
    uchar freq[58]={};
    unsigned width=0;
    bool match=false;
    #pragma unroll 1
    for(unsigned j=0;j<len;++j) {
        unsigned d=digits[j];
        if(limits[0] && ++freq[d]>=limits[d]) match=true;
        if(limits[58]) width+=widths[d];
    }
    return match || (limits[58] && (len<=41 || width<=746 || width>=1283));
}
__device__ __forceinline__ void check_address(uchar *pub,unsigned i,const SearchFilter& filter,Results *hits) {
    uchar raw[45];
    if (!i) memcpy(hits->sample,pub,32);
    if (filter.bitmap && pub[0]!=0) {
        // Leading zero bytes have special Base58 "1" semantics. Those take the exact path below.
        unsigned head=read_be(pub)>>8;
        unsigned tail=tail_value(pub)%11316496U;
        if (((filter.bitmap[head>>5]>>(head&31)) |
             (filter.bitmap[(1U<<19)+(tail>>5)]>>(tail&31))) & 1U) {
            unsigned slot=atomicAdd(&hits->count,1u);
            if(slot<65536) hits->idx[slot]=i;
        }
        return;
    }
    if (!filter.nodes && filter.slen && !tail_ok(pub,filter)) return;
    size_t len;
    auto digits=base58_encode(pub,&len,raw);
    bool primary=(!filter.nodes || filter.plen || filter.slen) && len>=filter.plen && len>=filter.slen;
    for(unsigned j=0;primary && j<filter.slen;++j)
        primary=digits[len-filter.slen+j]==filter.suffix[j];
    for(unsigned j=0;primary && j<filter.plen;++j)
        primary=digits[j]==filter.prefix[j];
    if (filter.counts &&
        extra_match(digits,len,filter.counts)) primary=true;
    // A 5-character border need not have a 4-character border. Slide a
    // four-digit window over all possible starts, checking the rest on demand.
    if (filter.same) {
        unsigned head=read_be(digits), window=read_be(digits+len-4);
        for(unsigned k=4;k<=len/2;++k) {
            if(k>=filter.same && window==head) {
                unsigned j=4;
                while(j<k && digits[j]==digits[len-k+j]) ++j;
                if(j==k){primary=true;break;}
            }
            window=(window>>8)|(unsigned(digits[len-k-1])<<24);
        }
    }
    if (!primary && (!filter.nodes || (!match_side(digits,len,1,filter) &&
        !match_side(digits+len-1,len,-1,filter)))) return;
    unsigned slot=atomicAdd(&hits->count,1u);
    if(slot<65536) hits->idx[slot]=i;
}
#ifdef USE_COMB
#include "comb.cuh"
#else
__global__ void search(const uchar *seeds, unsigned n, SearchFilter filter, Results *hits) {
    unsigned i = blockIdx.x*blockDim.x+threadIdx.x;
    if (i>=n) return;
    uchar pub[32], expanded[64];
    ed25519_create_keypair(pub, expanded, seeds + size_t(i)*32);
    check_address(pub,i,filter,hits);
}
#endif
#define TRY(x) do { cudaError_t err=(x); if(err!=cudaSuccess) return int(err); } while(0)
extern "C" void release_gpu(State *s) {
    if(!s) return;
    if(s->stream) cudaStreamSynchronize(s->stream);
    if(s->copy) { cudaStreamSynchronize(s->copy); cudaStreamDestroy(s->copy); }
    if(s->device) { cudaMemset(s->device,0,3*s->bytes); cudaDeviceSynchronize(); cudaFree(s->device); }
    for(auto p:s->host) if(p){ explicit_bzero(p,s->bytes); cudaFreeHost(p); }
    if(s->counts) cudaFree(s->counts);
    if(s->bitmap) cudaFree(s->bitmap);
    if(s->nodes) cudaFree(s->nodes);
    if(s->hits) cudaFree(s->hits);
    if(s->stream) cudaStreamDestroy(s->stream);
#ifdef USE_COMB
    if(s->table) cudaFree(s->table);
    if(s->temp) cudaFree(s->temp);
#endif
    delete s;
}
extern "C" int init_gpu(int id,unsigned n,State **out,uchar **buf) {
    TRY(cudaSetDevice(id));
    State *s=*out=new State;
    s->bytes=size_t(n)*32;
    TRY(cudaStreamCreateWithFlags(&s->stream,cudaStreamNonBlocking));
    TRY(cudaStreamCreateWithFlags(&s->copy,cudaStreamNonBlocking));
    TRY(cudaMalloc(&s->device,3*s->bytes));
    TRY(cudaMalloc(&s->hits,sizeof(Results)));
#ifdef USE_COMB
    TRY(cudaMalloc(&s->table,sizeof(ge8_comb_table)));
    TRY(cudaMalloc(&s->temp,COMB_TABLE_LEN*sizeof(ge8_niels)));
    build_comb_table8<<<COMB_WINDOWS,256,0,s->stream>>>(s->temp);
    TRY(cudaGetLastError());
    normalize_comb_table8<<<(COMB_TABLE_LEN+127)/128,128,0,s->stream>>>(s->temp,s->table);
    TRY(cudaGetLastError());
    TRY(cudaStreamSynchronize(s->stream));
    TRY(cudaFree(s->temp));
    s->temp=nullptr;
#endif
    for(int j=0;j<3;++j){TRY(cudaMallocHost(&s->host[j],s->bytes));buf[j]=s->host[j];}
    return 0;
}
extern "C" int set_mask(State *s,const unsigned *bits,size_t len){
    TRY(cudaMalloc(&s->bitmap,len*sizeof(unsigned)));
    TRY(cudaMemcpy(s->bitmap,bits,len*sizeof(unsigned),cudaMemcpyHostToDevice));
    return 0;
}
extern "C" int set_rules(State *s,const unsigned *nodes,unsigned count,unsigned repeat){
    if(s->nodes){ TRY(cudaFree(s->nodes)); s->nodes=nullptr; }
    size_t bytes=size_t(count)*59*sizeof(unsigned);
    TRY(cudaMalloc(&s->nodes,bytes));
    TRY(cudaMemcpy(s->nodes,nodes,bytes,cudaMemcpyHostToDevice));
    s->repeat=repeat;
    return 0;
}
extern "C" int upload(State *s,int slot) {
    TRY(cudaMemcpyAsync(s->device+slot*s->bytes,s->host[slot],s->bytes,cudaMemcpyHostToDevice,s->copy));
    return 0;
}
extern "C" int launch(State *s,int slot,unsigned n,unsigned block,const Filter *f) {
    bool extras=f->counts[0] || f->counts[58];
    if(extras && memcmp(s->cached,f->counts,sizeof(s->cached))) {
        if(!s->counts) TRY(cudaMalloc(&s->counts,sizeof(s->cached)));
        TRY(cudaMemcpy(s->counts,f->counts,sizeof(s->cached),cudaMemcpyHostToDevice));
        memcpy(s->cached,f->counts,sizeof(s->cached));
    }
    SearchFilter rules{*f,extras?s->counts:nullptr,s->nodes,s->repeat,s->bitmap};
    TRY(cudaMemsetAsync(s->hits,0,36,s->stream));
    TRY(cudaStreamSynchronize(s->copy));
#ifdef USE_COMB
    search<<<(n/ITEMS+block-1)/block,block,0,s->stream>>>(s->device+slot*s->bytes,n,rules,s->hits,s->table);
#else
    search<<<(n+block-1)/block,block,0,s->stream>>>(s->device+slot*s->bytes,n,rules,s->hits);
#endif
    TRY(cudaGetLastError());
    return 0;
}
extern "C" int collect(State *s,Results *r) {
    TRY(cudaStreamSynchronize(s->stream));
    TRY(cudaMemcpy(r,s->hits,36,cudaMemcpyDeviceToHost));
    if (r->count && r->count<=65536)
        TRY(cudaMemcpy(r->idx,s->hits->idx,4*r->count,cudaMemcpyDeviceToHost));
    return 0;
}
