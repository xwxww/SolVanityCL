use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::SeqCst};

pub struct Limit {
    remaining: AtomicU64,
    stopped: AtomicBool,
    pub saved: AtomicU64,
}
impl Limit {
    pub fn new(mib: u64) -> Self {
        assert!(mib > 0);
        Self {
            remaining: AtomicU64::new(mib.checked_mul(1 << 20).unwrap()),
            stopped: AtomicBool::new(false),
            saved: AtomicU64::new(0),
        }
    }
    pub fn stopped(&self) -> bool {
        self.stopped.load(SeqCst)
    }
    fn stop(&self, reason: &str) {
        if !self.stopped.swap(true, SeqCst) {
            eprintln!("OUTPUT STOP: {reason}. No files deleted. Pending matches may be skipped.");
        }
    }
    pub fn check_space(&self) {
        let mut out = std::mem::MaybeUninit::uninit();
        if unsafe { libc::statvfs(b".\0".as_ptr().cast(), out.as_mut_ptr()) } != 0 {
            self.stop("cannot read free space");
            return;
        }
        let stat = unsafe { out.assume_init() };
        if stat.f_bavail.saturating_mul(stat.f_frsize) <= (1 << 30)
            || (stat.f_files > 0 && stat.f_favail < 4096)
        {
            self.stop("low disk space or inodes");
        }
    }
    pub fn reserve(&self, n: u64) -> bool {
        if self.stopped() {
            return false;
        }
        if self
            .remaining
            .fetch_update(SeqCst, SeqCst, |x| x.checked_sub(n))
            .is_err()
        {
            self.stop("output limit reached");
            return false;
        }
        true
    }
}
#[test]
fn shared_limit() {
    let l = Limit::new(1);
    assert!(l.reserve(1048575));
    assert!(!l.reserve(2));
    assert!(!l.reserve(1));
}
