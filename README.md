# SolVanityCL · Rust + CUDA

Linux x86_64 / NVIDIA sm_120 的 Ed25519 靓号搜索实验版。原有 Python + OpenCL 入口保留，见 [OPENCL.md](OPENCL.md)。Dockerfile 仍对应原版。Rust 默认使用 [vanity 的 CUDA Ed25519 组件](vendor/vanity/README.md)，从本仓库的 OpenCL 源码适配 Base58 代码。用 `--no-default-features` 编译可切回早期 CUDA 实现。

**安全边界**：默认仅测速，退出即丢弃结果。重要钱包应在隔离的可信自有硬件生成。宿主机、驱动、镜像可以读取运行中的种子，预计算表访问也没有恒定时间保证。密文只保护落盘内容。没有经过独立安全审计。

## 构建与验证

依赖 Rust 1.75+、Cargo、g++、Python 3、CUDA Toolkit 12.8（nvcc、cudart）、libsodium-dev 和 libssl-dev。CUDA_HOME 默认 /usr/local/cuda。离线解密和回环测试另需 PyNaCl、base58。

```sh
cargo build --locked --release
cargo test --locked --release
python3 verify.py 0
# 单卡，30 秒，不保存结果
SV_RNG_THREADS=8 target/release/svbench 0 30 21 256 - - --collect
# 双卡
SV_RNG_THREADS=4 target/release/svbench 0,1 30 21 256 - - --collect
# 分别测试 pump、重复字符、词典和临时加密输出
SV_RNG_THREADS=8 python3 bench/compare.py 10
```

参数顺序为 GPU 编号、计时秒数、每卡批次的 log2（10 到 22）、每块线程数、必配前缀或 -、必配后缀或 -、可选收件公钥路径、附加规则。前两个匹配条件组合为一条 AND 规则。附加规则各自独立，满足任一条即收录。默认区分大小写。SV_RNG_THREADS 为每卡 CPU 随机数线程数，允许 1 到 16。默认将进程可用的逻辑 CPU 数均分给各卡，每卡至少 1 个、最多 8 个。建议同时测试 6、8 和 12，视 CPU 配额和内存带宽而定。

| 参数 | 行为 |
|---|---|
| `--collect` | 内置[词典](dictionaries/vanity.txt)首尾匹配，或首尾连续至少 4 个相同字符 |
| `--repeat=5` | 将连续字符门槛改为 5，允许 2 到 44 |
| `--dict=words.txt` | 运行时追加首尾词典。空白分隔，# 后为注释。~akbot 展开合法大小写组合 |
| `--prefix=abcd,ABCD` / `--suffix=pump,meme` | 单侧附加词，可重复指定 |
| `--byte-filter` | 实验性字节预筛，仅用于两个位置参数均为 - 且所有附加规则至少 4 位时。CPU 精确判定 |

Base58 不包含 0、O、I、l。连续 a 与 A 分开计算。内置词典编译时嵌入，修改后重新构建，或用 --dict 读取外部文件。双侧展开后合计最多 1024 条。极短规则会放大复核和存储成本，每批超过 65536 个候选会报错退出，应降低批次大小。每卡预热三批，预热不计速，提供公钥时预热命中也保存。

## 加密输出

仅在可信环境中使用。先在离线端空目录运行 `python3 /path/to/offline.py init`，备份 recipient.key。仅将 recipient.pub 传给计算端并核对完整性。它是独立的 libsodium box 收件公钥，不是钱包公钥或 SSH 公钥。

```sh
# 在可信机器的专用输出目录执行，先用短时测试核对可恢复性和磁盘增长
SV_RNG_THREADS=8 /path/to/svbench 0 5 21 256 - - recipient.pub --collect
# 离线端，密文与 recipient.key 放在同一个受保护目录
python3 /path/to/offline.py open *.svpack
```

单规则模式输出独占创建的 0600 .sealed。多规则模式分线程追加到不同的 0600 .svpack，每行是公开地址、全部标签、密文十六进制，制表符分隔。同一候选只写一次。地址和标签为明文，标签不能作为可信证据。收件端检查密钥、地址和签名后创建明文钱包 JSON。sealed box 不证明发送方身份。请防止磁盘写满，避免云同步。异常终止可能丢失未落盘记录，不能保证擦除所有临时副本。

## 测试方法

每卡使用常驻线程池和三组缓冲区并行生成 OpenSSL 随机种子、传输和计算。GPU 使用前缀树和反向后缀树。CPU 通过有界队列复核每批首项和所有命中，统计含队列排空时间。固定测试向量和基准数据不得用作钱包。测试检查有限样本，不能证明没有漏报。

- `python3 baseline.py 15 Abcdefghij single` 使用原版 OpenCL Searcher，另需 pyopencl、click、base58、PyNaCl 和 NVIDIA OpenCL ICD。
- bench/upstream.cu 是用于上游 d77da39 CUDA 接口的固定输入计时驱动，bench/profile.cu 只测重复公开输入的 GPU 计算。两者都不保存钱包，不能当作完整流程性能。

### RTX 5090 单卡短测

Ryzen 7 7800X3D，8 个随机数线程，批次 2^21，CUDA block 256。运行 `SV_RNG_THREADS=8 python3 bench/compare.py 8`，每项预热 3 批后单独计时 8 秒。速度单位为百万候选地址/秒。

| 匹配和输出方式 | 速度 |
| --- | ---: |
| 单后缀 pump | 749.06 |
| 首尾重复至少 4 位 | 750.45 |
| 完整词典和重复规则 | 748.51 |
| 同上并加密写入临时目录 | 732.11 |

每批新建线程的旧版在同机 8 线程时全词典为 637.78。新版复用线程池，每个任务最多填充 256 KiB，空闲线程可接手未完成的任务。每个候选仍使用 OpenSSL 提供的 32 字节随机种子。短测含 CPU 复核和队列排空，不含启动、预计算和离线解密。短时写入可能利用文件系统缓存，未测持续落盘吞吐。本次加密测试含预热写入约 56 MB，长时间收集前请核对磁盘容量。

### 长重复词与容量控制

- `--collect --min-suffix=5` 保留完整前缀词典，只有匹配至少 5 位的后缀才计入。CPU 会沿词典里的双字符重复词扩展至完整重复次数，例如 bobo、bobobo、nononono。多条规则命中同一地址只写一次。普通四位单词后面多一个任意字符不算五位匹配。
- 默认不提供收件公钥时只统计。提供公钥后可另加 `--save-rare` 只保存主规则、至少 6 位的匹配、akbot 的有效大小写组合、连续至少 4 个 a、A 或 1。该选项会放弃其他短词，仅在明确接受时使用。
- 每次进程默认共享 1024 MiB 输出预算，用 `SV_MAX_MIB` 指定正整数覆盖。多卡多线程共享，重启后重新计数。包按记录字节计，单个 sealed 文件按 4096 字节估算。每批检查输出目录，剩余空间不超过 1 GiB、可用 inode 不足 4096 或检查失败时停止。达到保护条件后刷盘并以状态 2 退出，不删旧文件，尚未保存的命中可能丢弃。预算不包括解密后文件、其他进程和文件系统开销。
- `python3 bench/storage.py` 用临时密钥验证容量上限和解密。测速计数不含预热，保存数含预热。单独的 JSON 小文件可能比密文包占用多得多的磁盘空间。

### 首尾相同的地址

在完整词典上添加独立规则，普通后缀至少 5 位，首尾相同从 4 位起。下面的命令只测速。

```sh
target/release/svbench 0 10 21 256 - - --collect --min-suffix=5 --same-ends
```

- `--same-ends` 区分大小写、同序比较，收录内置词典、额外 `--dict` 中的同词、已知双字符词的连续重复，以及任意 Base58 单字符重复，例如 bbbb…bbbb 和 2222…2222。依次检查 4 位到地址长度的一半，不重叠，只记录最长的相同部分。如 `akbot…akbot` 直接命中 5 位。可以单独用 `--same-ends=5` 提高起点。只收集首尾同词用 `--same-ends`，不附加 `--collect`。小写 l 无法编码，词典收录 LoLo 和 1o1o。
- 设置环境变量 `SV_MAX_SAVED=20` 可在写入 20 条后结束进程。仅在提供收件公钥时生效，计入预热和所有规则。程序退出不会自动退租。
- 该规则需要完整 Base58 数字，不能与 `--byte-filter` 同用。即使开启 `--save-rare`，首尾相同的结果也会保留。
- 提供收件公钥后，首尾相同的记录优先进入单独的 `same-ends/*.svpack`，其余记录保存在当前目录。每个候选只保存一次。离线端用 `python3 /path/to/offline.py open same-ends/*.svpack` 校验并解密到本地 `same-ends/`。明文私钥只应保存在可信设备上。

同时收集首尾同词和单侧连续 7 位以上时，可以设置 `SV_COUNT_SAME_ONLY=1`，让保存数量上限仅统计首尾同词。所有输出仍共享磁盘预算。下例最多运行一小时。

```sh
SV_COUNT_SAME_ONLY=1 SV_MAX_SAVED=20 target/release/svbench 0 3600 21 256 - - recipient.pub --same-ends --repeat=7
```

### 全地址字符统计和长度

- `--count=14 --count=m:12` 对完整 Base58 文本计数，无需相邻。先给所有字符设置门槛，再单独覆盖小写 m。大小写独立，门槛范围为 8 到 44，多个命中合并存一份。只传 `--count=mw:12` 则仅统计 m 和 w。低门槛可能产生大量输出。
- `--extremes` 额外保留不超过 41 位的地址，以及按 Arial 近似字宽计分不超过 746 或至少 1283 的地址。每个字符的步进宽度以 1/40 em 为单位取整，忽略字距调整。分数与具体钱包所用字体可能有差异，等宽字体下显示宽度仅随字符数变化。常见 44 位地址已达最长，单凭 44 位不会触发保存。
- 两种规则都需要完整的 Base58 数字，不能搭配 `--byte-filter`。下例只测速，未传收件公钥。

```sh
target/release/svbench 0 10 21 256 - - --same-ends --repeat=7 --count=14 --count=m:12 --extremes
```
