// Fixed public inputs for measuring device work only. Never exports matches.
#include "../src/gpu.cu"
#include <cstdio>
int main(){
    unsigned n=1u<<21;
    State *s=nullptr;
    uchar *p[3];
    if(init_gpu(0,n,&s,p))return 1;
    for(unsigned i=0;i<n;i++){memset(p[0]+i*32,0,32);memcpy(p[0]+i*32,&i,4);}
    if(upload(s,0))return 2;
    Filter f{};
    f.slen=10;
    cudaEvent_t a,b;
    cudaEventCreate(&a); cudaEventCreate(&b);
    if(launch(s,0,n,256,&f))return 3;
    cudaEventRecord(a,s->stream);
    for(int i=0;i<1000;i++)if(launch(s,0,n,256,&f))return 4;
    cudaEventRecord(b,s->stream);
    if(cudaEventSynchronize(b)!=cudaSuccess)return 5;
    float ms;
    cudaEventElapsedTime(&ms,a,b);
    printf("device only, repeated fixtures %.2f M/s\n",n/ms);
    release_gpu(s);
}
