// Only benchmarks the public CUDA interface. Fixed test data, no wallet output.
#include "vanity_keypair.h"
#include <chrono>
#include <cstdio>
#include <cstring>
int main() {
    const char *alphabet="123456789ABCDEFGHJKLMNPQRSTUVWXYZabcdefghijkmnopqrstuvwxyz";
    uint8_t blob[18]={1,0,0,0,0,10,0,10};
    for(int j=0;j<10;j++) blob[8+j]=strchr(alphabet,"Abcdefghij"[j])-alphabet;
    auto ctx=gpu_keypair_init(0,blob,sizeof(blob),false);
    if(!ctx) return 2;
    using clock=std::chrono::steady_clock;
    uint64_t total=0;
    double elapsed=0;
    for(int i=0;i<=15;i++){
        uint8_t seed[32]={},out[40]={};
        seed[0]=i;
        auto start=clock::now();
        gpu_keypair_launch(ctx,seed);
        if(cudaDeviceSynchronize()!=cudaSuccess) return 3;
        gpu_keypair_read(ctx,out);
        uint64_t count;
        memcpy(&count,out+32,8);
        if(i){elapsed+=std::chrono::duration<double>(clock::now()-start).count();total+=count;}
        printf("round %d candidates %llu\n",i,(unsigned long long)count);
        fflush(stdout);
    }
    printf("upstream CUDA: %.3f M/s over %.3fs\n",total/elapsed/1e6,elapsed);
    gpu_keypair_destroy(ctx);
}
