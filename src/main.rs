// GPL-3.0-only. Linux x86_64, CUDA 12.8+, OpenSSL 3, libsodium.
mod limit;
mod rules;
use rules::Rules;
use std::{
    env,
    ffi::c_void,
    fs::OpenOptions,
    io::Write,
    os::unix::fs::OpenOptionsExt,
    ptr,
    sync::{Arc, Barrier},
    thread,
    time::{Duration, Instant},
};
const ABC: &[u8] = b"123456789ABCDEFGHJKLMNPQRSTUVWXYZabcdefghijkmnopqrstuvwxyz";
#[repr(C)]
struct Filter {
    prefix: [u8; 44],
    suffix: [u8; 44],
    plen: u32,
    slen: u32,
    same: u32,
    counts: [u8; 60],
}
#[repr(C)]
struct Results {
    count: u32,
    sample: [u8; 32],
    idx: [u32; 65536],
}
extern "C" {
    fn init_gpu(id: i32, n: u32, s: *mut *mut c_void, b: *mut *mut u8) -> i32;
    fn release_gpu(s: *mut c_void);
    fn set_mask(s: *mut c_void, bits: *const u32, len: usize) -> i32;
    fn set_rules(s: *mut c_void, nodes: *const u32, count: u32, repeat: u32) -> i32;
    fn upload(s: *mut c_void, slot: i32) -> i32;
    fn launch(s: *mut c_void, slot: i32, n: u32, block: u32, f: *const Filter) -> i32;
    fn collect(s: *mut c_void, r: *mut Results) -> i32;
    fn RAND_priv_bytes(p: *mut u8, n: i32) -> i32;
    fn sodium_init() -> i32;
    fn sodium_memzero(p: *mut u8, n: usize);
    fn crypto_sign_seed_keypair(pk: *mut u8, sk: *mut u8, seed: *const u8) -> i32;
    fn crypto_box_seal(c: *mut u8, m: *const u8, n: u64, pk: *const u8) -> i32;
    fn prctl(option: i32, ...) -> i32;
}
struct Gpu(*mut c_void);
impl Drop for Gpu {
    fn drop(&mut self) {
        unsafe { release_gpu(self.0) }
    }
}
struct Secret([u8; 64]);
impl Drop for Secret {
    fn drop(&mut self) {
        unsafe { sodium_memzero(self.0.as_mut_ptr(), 64) }
    }
}
fn cuda(err: i32) {
    assert_eq!(err, 0, "CUDA error {err}")
}
fn encode(pk: &[u8; 32]) -> String {
    let mut d = vec![b'1'; pk.iter().take_while(|&&b| b == 0).count()];
    let mut digits = Vec::<u8>::new();
    for &b in pk {
        let mut c = b as u16;
        for x in &mut digits {
            c += 256 * (*x as u16);
            *x = (c % 58) as u8;
            c /= 58;
        }
        while c > 0 {
            digits.push((c % 58) as u8);
            c /= 58;
        }
    }
    d.extend(digits.iter().rev().map(|&x| ABC[x as usize]));
    String::from_utf8(d).unwrap()
}
fn pattern(v: &str) -> [u8; 44] {
    assert!(v.len() <= 44);
    let mut a = [0; 44];
    for (i, b) in v.bytes().enumerate() {
        a[i] = ABC.iter().position(|&c| c == b).expect("invalid Base58") as u8;
    }
    a
}
struct Config {
    limit: limit::Limit,
    rare_only: bool,
    count_same_only: bool,
    slots: std::sync::atomic::AtomicU64,
    n: u32,
    block: u32,
    seconds: u64,
    pre: String,
    suf: String,
    recipient: Option<[u8; 32]>,
    rules: Rules,
    byte_filter: bool,
}
struct Batch {
    measured: bool,
    sample: [u8; 32],
    seeds: Vec<[u8; 32]>,
}
impl Drop for Batch {
    fn drop(&mut self) {
        unsafe {
            sodium_memzero(self.seeds.as_mut_ptr().cast(), self.seeds.len() * 32);
        }
    }
}
fn verify_hits(
    id: i32,
    lane: usize,
    c: &Config,
    rx: std::sync::mpsc::Receiver<Batch>,
) -> (u64, std::collections::BTreeMap<String, u64>) {
    let mut hits = 0;
    let mut counts = std::collections::BTreeMap::<String, u64>::new();
    let open_pack = |folder: &str| {
        let file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(format!(
                "{folder}hits-{}-{id}-{lane}-{}.svpack",
                std::process::id(),
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap()
                    .as_nanos()
            ))
            .unwrap();
        std::io::BufWriter::new(file)
    };
    let mut pack = (c.rules.active() && c.recipient.is_some()).then(|| open_pack(""));
    let mut same_pack =
        (c.rules.same > 0 && c.recipient.is_some()).then(|| open_pack("same-ends/"));
    for batch in rx {
        if c.recipient.is_some() && !c.limit.stopped() {
            c.limit.check_space();
        }
        for (j, seed) in batch.seeds.iter().enumerate() {
            let mut sk = Secret([0; 64]);
            let mut pk = [0; 32];
            unsafe {
                assert_eq!(
                    crypto_sign_seed_keypair(pk.as_mut_ptr(), sk.0.as_mut_ptr(), seed.as_ptr()),
                    0
                )
            }
            if j == 0 {
                assert_eq!(pk, batch.sample, "GPU sample disagrees with libsodium");
                continue;
            }
            let addr = encode(&pk);
            let primary = (!c.pre.is_empty() || !c.suf.is_empty())
                && addr.starts_with(&c.pre)
                && addr.ends_with(&c.suf);
            let mut tags = c.rules.labels(&addr);
            if primary {
                tags.push("primary".into());
            }
            if (c.rules.same > 0 || c.byte_filter || c.rules.min_suffix > 0) && tags.is_empty() {
                continue;
            }
            assert!(!tags.is_empty(), "GPU false positive");
            if batch.measured {
                hits += 1;
                for tag in &tags {
                    *counts.entry(tag.clone()).or_default() += 1;
                }
            }
            if let Some(key) = &c.recipient {
                let same = tags.first().is_some_and(|t| t.starts_with("same:"));
                if c.limit.stopped() || (!same && c.rare_only && !primary && !rules::rare(&tags)) {
                    continue;
                }
                if (same || !c.count_same_only)
                    && c.slots
                        .fetch_update(
                            std::sync::atomic::Ordering::Relaxed,
                            std::sync::atomic::Ordering::Relaxed,
                            |n| n.checked_sub(1),
                        )
                        .is_err()
                {
                    continue;
                }
                let label = tags.join(",");
                let charge = if pack.is_some() {
                    (addr.len() + label.len() + 227) as u64
                } else {
                    4096
                };
                if !c.limit.reserve(charge) {
                    continue;
                }
                let mut sealed = [0u8; 112];
                unsafe {
                    assert_eq!(
                        crypto_box_seal(sealed.as_mut_ptr(), sk.0.as_ptr(), 64, key.as_ptr()),
                        0
                    )
                }
                if let Some(writer) = (if same { &mut same_pack } else { &mut pack }).as_mut() {
                    write!(writer, "{addr}\t{}\t", label).unwrap();
                    for byte in sealed {
                        write!(writer, "{byte:02x}").unwrap();
                    }
                    writeln!(writer).unwrap();
                    c.limit
                        .saved
                        .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                    continue;
                }
                let mut file = OpenOptions::new()
                    .write(true)
                    .create_new(true)
                    .mode(0o600)
                    .open(format!("{addr}.sealed"))
                    .unwrap();
                file.write_all(&sealed).unwrap();
                file.sync_all().unwrap();
                c.limit
                    .saved
                    .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            }
        }
        for writer in [&mut pack, &mut same_pack].into_iter().flatten() {
            writer.flush().unwrap();
        }
    }
    for writer in [pack, same_pack].into_iter().flatten() {
        writer.get_ref().sync_all().unwrap();
    }
    (hits, counts)
}
fn count_table(r: &Rules) -> [u8; 60] {
    let mut table = [0u8; 60];
    if !r.counts.is_empty() {
        table[..58].copy_from_slice(&r.counts);
    }
    table[58] = r.extremes as u8;
    table
}
fn worker(id: i32, c: &Arc<Config>, gate: &Barrier, jobs: usize) -> (Instant, Instant, u64, u64) {
    let mut g = Gpu(ptr::null_mut());
    let mut buf = [ptr::null_mut(); 3];
    let f = Filter {
        prefix: pattern(&c.pre),
        suffix: pattern(&c.suf),
        plen: c.pre.len() as _,
        slen: c.suf.len() as _,
        same: c.rules.same as _,
        counts: count_table(&c.rules),
    };
    unsafe { cuda(init_gpu(id, c.n, &mut g.0, buf.as_mut_ptr())) }
    if c.rules.active() {
        let nodes = c.rules.trie();
        unsafe {
            cuda(set_rules(
                g.0,
                nodes.as_ptr().cast(),
                nodes.len() as u32,
                c.rules.repeat as u32,
            ))
        }
    }
    if c.byte_filter {
        let mask = c.rules.bitmap();
        unsafe {
            cuda(set_mask(g.0, mask.as_ptr(), mask.len()));
        }
    }
    let lanes = if c.rules.active() && c.recipient.is_some() {
        4
    } else {
        1
    };
    let mut senders = Vec::new();
    let mut receivers = Vec::new();
    for lane in 0..lanes {
        let (tx, rx) = std::sync::mpsc::sync_channel(2);
        let cfg = Arc::clone(c);
        senders.push(tx);
        receivers.push(thread::spawn(move || verify_hits(id, lane, &cfg, rx)));
    }
    let mut result = Box::new(Results {
        count: 0,
        sample: [0; 32],
        idx: [0; 65536],
    });
    use rayon::prelude::*;
    let pool = rayon::ThreadPoolBuilder::new()
        .num_threads(jobs)
        .build()
        .unwrap();
    let fill = |i: usize| {
        // Only the spare pinned buffer is mutable. Both CUDA streams use other slots.
        let bytes = unsafe { std::slice::from_raw_parts_mut(buf[i], 32 * c.n as usize) };
        let randomize = |slice: &mut [u8]| unsafe {
            assert_eq!(
                RAND_priv_bytes(slice.as_mut_ptr(), slice.len() as i32),
                1,
                "CSPRNG failed"
            );
        };
        if jobs == 1 {
            randomize(bytes);
            return;
        }
        // Small tasks let idle workers steal work. par_chunks_mut includes the final
        // partial chunk even when the thread count does not divide the buffer size.
        let len = bytes.len().div_ceil(jobs).min(256 * 1024);
        pool.install(|| bytes.par_chunks_mut(len).for_each(randomize));
    };
    fill(0);
    unsafe { cuda(upload(g.0, 0)) }
    fill(1);
    let mut slot = 0usize;

    let mut batches = 0u64;
    let mut start = Instant::now();
    loop {
        if batches == 3 {
            gate.wait();
            start = Instant::now();
        }
        unsafe { cuda(launch(g.0, slot as i32, c.n, c.block, &f)) }
        // The compute stream reads slot, the copy stream reads next, and the CPU fills spare.
        unsafe { cuda(upload(g.0, ((slot + 1) % 3) as i32)) }
        fill((slot + 2) % 3);
        unsafe { cuda(collect(g.0, &mut *result)) }
        assert!(
            result.count <= 65536,
            "result overflow, decrease batch size"
        );
        // Only sample and hit seeds are copied; never pass a pointer into a reused slot.
        let mut batch = Batch {
            measured: batches >= 3,
            sample: result.sample,
            seeds: vec![[0; 32]; result.count as usize + 1],
        };
        for (j, seed) in batch.seeds.iter_mut().enumerate() {
            let idx = if j == 0 { 0 } else { result.idx[j - 1] };
            assert!(idx < c.n);
            unsafe {
                ptr::copy_nonoverlapping(buf[slot].add(idx as usize * 32), seed.as_mut_ptr(), 32);
            }
        }
        senders[batches as usize % lanes]
            .send(batch)
            .expect("verification worker stopped");
        batches += 1;
        slot = (slot + 1) % 3;
        if batches > 3
            && (c.limit.stopped()
                || c.slots.load(std::sync::atomic::Ordering::Relaxed) == 0
                || start.elapsed() >= Duration::from_secs(c.seconds))
        {
            break;
        }
    }
    drop(senders);
    let mut hits = 0;
    let mut counts = std::collections::BTreeMap::<String, u64>::new();
    for job in receivers {
        let (n, labels) = job.join().unwrap();
        hits += n;
        for (label, count) in labels {
            *counts.entry(label).or_default() += count;
        }
    }
    let end = Instant::now();
    if c.rules.active() {
        println!("GPU {id} labels {counts:?}");
    }
    let total = (batches - 3) * u64::from(c.n);
    println!(
        "GPU {id}: {:.3} MH/s, {hits} verified hits, {:.3}s",
        total as f64 / (end - start).as_secs_f64() / 1e6,
        (end - start).as_secs_f64()
    );
    (start, end, total, hits)
}
fn main() {
    let a: Vec<_> = env::args().collect();
    assert!(
        a.len()>=7,
        "svbench GPU_IDS SECONDS BATCH_BITS BLOCK PREFIX|- SUFFIX|- [recipient-public-key-file] [--collect] [--repeat=N] [--prefix=a,b] [--suffix=c,d]"
    );
    unsafe {
        assert!(sodium_init() >= 0);
        assert_eq!(prctl(4, 0usize, 0usize, 0usize, 0usize), 0);
    }
    let mut ids: Vec<i32> = a[1].split(',').map(|s| s.parse().unwrap()).collect();
    ids.sort();
    ids.dedup();
    assert!(ids[0] >= 0);
    let bits: u32 = a[3].parse().unwrap();
    assert!((10..=22).contains(&bits));
    let parse = |s: &str| {
        if s == "-" {
            String::new()
        } else {
            s.to_owned()
        }
    };
    let has_key = a.get(7).map_or(false, |s| !s.starts_with("--"));
    let byte_filter = a.iter().skip(7).any(|s| s == "--byte-filter");
    let rare_only = a.iter().skip(7).any(|s| s == "--save-rare");
    assert!(
        !rare_only || (has_key && a.iter().skip(8).any(|s| s == "--collect")),
        "--save-rare requires recipient and --collect"
    );
    let flags: Vec<_> = a[7 + usize::from(has_key)..]
        .iter()
        .filter(|s| s.as_str() != "--byte-filter" && s.as_str() != "--save-rare")
        .cloned()
        .collect();
    let rules = Rules::parse(&flags);
    assert!(
        !byte_filter || (rules.same == 0 && rules.counts.is_empty() && !rules.extremes),
        "--same-ends, --extremes and --count require exact filtering"
    );
    if has_key && rules.same > 0 {
        use std::os::unix::fs::DirBuilderExt;
        let dir = std::path::Path::new("same-ends");
        if !dir.exists() {
            std::fs::DirBuilder::new().mode(0o700).create(dir).unwrap();
        }
        assert!(dir.symlink_metadata().unwrap().is_dir());
    }
    let pre = parse(&a[5]);
    let suf = parse(&a[6]);
    assert!(
        !byte_filter || (rules.active() && pre.is_empty() && suf.is_empty()),
        "use - - with --byte-filter plus dictionary rules"
    );
    assert!(
        suf.is_empty() || suf.len() >= rules.min_suffix,
        "primary suffix shorter than minimum"
    );
    pattern(&pre);
    pattern(&suf);
    // Guarantee room for all simultaneous hits on very broad rules.
    let broad = rules.repeat == 2
        || rules
            .prefix
            .iter()
            .chain(rules.suffix.iter())
            .any(|s| s.len() <= 2)
        || (!pre.is_empty() && pre.len() <= 2)
        || (!suf.is_empty() && suf.len() <= 2);
    let bits = if broad { bits.min(16) } else { bits };
    let max_saved =
        env::var("SV_MAX_SAVED").map_or(u64::MAX, |s| s.parse().expect("invalid SV_MAX_SAVED"));
    assert!(max_saved > 0);
    let count_same_only = env::var("SV_COUNT_SAME_ONLY").as_deref() == Ok("1");
    assert!(
        !count_same_only || rules.same > 0,
        "SV_COUNT_SAME_ONLY requires --same-ends"
    );
    let c = Arc::new(Config {
        count_same_only,
        slots: std::sync::atomic::AtomicU64::new(max_saved),
        rare_only,
        limit: limit::Limit::new(
            env::var("SV_MAX_MIB").map_or(1024, |s| s.parse().expect("invalid SV_MAX_MIB")),
        ),
        n: 1 << bits,
        block: a[4].parse().unwrap(),
        seconds: a[2].parse().unwrap(),
        pre,
        suf,
        rules,
        byte_filter,
        recipient: a.get(7).filter(|_| has_key).map(|f| {
            std::fs::read(f)
                .unwrap()
                .try_into()
                .expect("32-byte libsodium box public key required")
        }),
    });
    assert!(c.seconds > 0 && matches!(c.block, 32 | 64 | 96 | 128 | 160 | 192 | 256));
    assert!(c.rules.active() || !c.pre.is_empty() || !c.suf.is_empty());
    println!(
        "GPUs {ids:?}, batch {}, block {}, encrypted output: {}",
        c.n,
        c.block,
        c.recipient.is_some()
    );
    // Fail fast on worker errors, including pre-barrier failures.
    std::panic::set_hook(Box::new(|e| {
        eprintln!("{e}");
        std::process::exit(1)
    }));
    let cpus = thread::available_parallelism().map_or(1, usize::from);
    let jobs = env::var("SV_RNG_THREADS").map_or_else(
        |_| (cpus / ids.len()).clamp(1, 8),
        |v| v.parse::<usize>().expect("invalid SV_RNG_THREADS"),
    );
    assert!((1..=16).contains(&jobs));
    println!("RNG threads per GPU: {jobs}");
    let gate = Arc::new(Barrier::new(ids.len()));
    let threads: Vec<_> = ids
        .into_iter()
        .map(|id| {
            let (c, b) = (c.clone(), gate.clone());
            thread::spawn(move || worker(id, &c, &b, jobs))
        })
        .collect();
    let rows: Vec<_> = threads.into_iter().map(|t| t.join().unwrap()).collect();
    if has_key {
        println!(
            "saved (including warmup): {}",
            c.limit.saved.load(std::sync::atomic::Ordering::Relaxed)
        );
    }
    let elapsed = rows.iter().map(|r| r.1).max().unwrap() - rows.iter().map(|r| r.0).min().unwrap();
    println!(
        "aggregate {:.3} MH/s, {} verified hits",
        rows.iter().map(|r| r.2).sum::<u64>() as f64 / elapsed.as_secs_f64() / 1e6,
        rows.iter().map(|r| r.3).sum::<u64>()
    );
    if c.limit.stopped() {
        std::process::exit(2);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn cuda_matches_libsodium() {
        // Public fixtures only. Compare full match sets to catch both missed and extra hits.
        let n = 8192u32;
        let mut g = Gpu(ptr::null_mut());
        let mut buf = [ptr::null_mut(); 3];
        let id = env::var("SV_TEST_GPU")
            .unwrap_or_else(|_| "0".into())
            .parse()
            .unwrap();
        unsafe {
            assert!(sodium_init() >= 0);
            cuda(init_gpu(id, n, &mut g.0, buf.as_mut_ptr()))
        }
        let mut addresses = Vec::new();
        let mut first = [0; 32];
        for i in 0..n {
            let mut seed = [0; 32];
            seed[..4].copy_from_slice(&i.to_le_bytes());
            let mut pk = [0; 32];
            let mut sk = Secret([0; 64]);
            unsafe {
                ptr::copy_nonoverlapping(seed.as_ptr(), buf[0].add(i as usize * 32), 32);
                assert_eq!(
                    crypto_sign_seed_keypair(pk.as_mut_ptr(), sk.0.as_mut_ptr(), seed.as_ptr()),
                    0
                )
            }
            if i == 0 {
                first = pk;
            }
            addresses.push(encode(&pk));
        }
        unsafe { cuda(upload(g.0, 0)) }
        let mut r = Box::new(Results {
            count: 0,
            sample: [0; 32],
            idx: [0; 65536],
        });
        let last = addresses.last().unwrap();
        for (prefix, suffix) in [
            ("", ""),
            ("1", ""),
            ("", "p"),
            ("A", "b"),
            ("", &last[last.len() - 6..]),
            (last.as_str(), ""),
            ("", last.as_str()),
        ]
        .into_iter()
        .chain([("", "MULTI")])
        {
            let multi = suffix == "MULTI";
            let mut rules = Rules::parse(&[
                "--collect".into(),
                "--repeat=2".into(),
                "--same-ends".into(),
                "--prefix=A,AB".into(),
                "--suffix=mp".into(),
            ]);
            // Low thresholds force real positives on the public fixture set.
            rules.extremes = true;
            rules.counts = vec![5; 58];
            rules.counts[ABC.iter().position(|&c| c == b'm').unwrap()] = 3;
            let suffix = if multi {
                let nodes = rules.trie();
                unsafe {
                    cuda(set_rules(
                        g.0,
                        nodes.as_ptr().cast(),
                        nodes.len() as u32,
                        rules.repeat as u32,
                    ))
                }
                ""
            } else {
                suffix
            };
            let f = Filter {
                prefix: pattern(prefix),
                suffix: pattern(suffix),
                plen: prefix.len() as u32,
                slen: suffix.len() as u32,
                same: if multi { rules.same as u32 } else { 0 },
                counts: if multi { count_table(&rules) } else { [0; 60] },
            };
            unsafe {
                cuda(launch(g.0, 0, n, 128, &f));
                cuda(collect(g.0, &mut *r))
            }
            assert_eq!(r.sample, first);
            let expected: Vec<_> = addresses
                .iter()
                .enumerate()
                .filter(|(_, s)| {
                    if multi {
                        !rules.labels(s).is_empty()
                    } else {
                        s.starts_with(prefix) && s.ends_with(suffix)
                    }
                })
                .map(|(i, _)| i as u32)
                .collect();
            let hits = &mut r.idx[..r.count as usize];
            hits.sort_unstable();
            assert_eq!(hits, expected);
        }
        // Force several hundred real positives at four digits on both ends.
        // GPU may over-select but CPU recheck must recover exactly the oracle set.
        let mut mask_rules = Rules::parse(&["--collect".into()]);
        for addr in addresses.iter().take(100) {
            mask_rules.prefix.insert(addr[..4].into());
            mask_rules.suffix.insert(addr[addr.len() - 4..].into());
        }
        let mask = mask_rules.bitmap();
        let nodes = mask_rules.trie();
        let f = Filter {
            prefix: [0; 44],
            suffix: [0; 44],
            plen: 0,
            slen: 0,
            same: 0,
            counts: [0; 60],
        };
        unsafe {
            cuda(set_rules(
                g.0,
                nodes.as_ptr().cast(),
                nodes.len() as u32,
                mask_rules.repeat as u32,
            ));
            cuda(set_mask(g.0, mask.as_ptr(), mask.len()));
            cuda(launch(g.0, 0, n, 128, &f));
            cuda(collect(g.0, &mut *r));
        }
        let mut selected = vec![false; n as usize];
        for &i in &r.idx[..r.count as usize] {
            assert!(!selected[i as usize]);
            selected[i as usize] = true;
        }
        for (i, addr) in addresses.iter().enumerate() {
            if !mask_rules.labels(addr).is_empty() {
                assert!(selected[i], "missed {addr}");
            }
        }
    }
}
