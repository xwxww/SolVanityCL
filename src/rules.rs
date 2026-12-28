//! The GPU gets two flat tries. The CPU independently rechecks every rule.
use super::{pattern, ABC};
use std::collections::BTreeSet;

// Arial advance widths in Base58 order, rounded to 1/40 em.
const WIDTH: [u8; 58] = [
    22, 22, 22, 22, 22, 22, 22, 22, 22, 27, 27, 29, 29, 27, 24, 31, 29, 20, 27, 22, 33, 29, 27, 31,
    29, 27, 24, 29, 27, 38, 27, 27, 24, 22, 22, 20, 22, 22, 11, 22, 22, 9, 9, 20, 33, 22, 22, 22,
    22, 13, 20, 11, 22, 20, 29, 20, 20, 20,
];
#[derive(Default)]
pub struct Rules {
    pub repeat: usize,
    pub extremes: bool,
    pub counts: Vec<u8>,
    pub same: usize,
    same_words: BTreeSet<String>,
    pub min_suffix: usize,
    pub prefix: BTreeSet<String>,
    pub suffix: BTreeSet<String>,
}
impl Rules {
    pub fn parse(flags: &[String]) -> Self {
        let mut r = Self::default();
        if flags.iter().any(|v| v == "--collect") {
            r.repeat = 4;
            r.load(include_str!("../dictionaries/vanity.txt"));
        }
        for flag in flags {
            if flag == "--extremes" {
                r.extremes = true;
                continue;
            }
            if flag == "--same-ends" {
                r.same = 4;
                continue;
            }
            if flag == "--collect" {
                continue;
            }
            let (kind, value) = flag
                .split_once('=')
                .expect("expected --collect, --repeat=N, --prefix=... or --suffix=...");
            if kind == "--count" {
                if r.counts.is_empty() {
                    r.counts = vec![255; 58];
                }
                let (chars, number) = value.split_once(':').unwrap_or(("*", value));
                let threshold = number.parse::<u8>().expect("invalid count threshold");
                assert!((8..=44).contains(&threshold) && !chars.is_empty());
                if chars == "*" {
                    r.counts.fill(threshold);
                } else {
                    for ch in chars.bytes() {
                        r.counts[ABC
                            .iter()
                            .position(|&x| x == ch)
                            .expect("invalid Base58 character")] = threshold;
                    }
                }
                continue;
            }
            if kind == "--same-ends" {
                r.same = value.parse().expect("invalid same-ends length");
                assert!((4..=22).contains(&r.same));
                continue;
            }
            if kind == "--min-suffix" {
                r.min_suffix = value.parse().expect("invalid suffix minimum");
                assert!((1..=44).contains(&r.min_suffix));
                continue;
            }
            if kind == "--dict" {
                r.load(&std::fs::read_to_string(value).expect("cannot read dictionary"));
                continue;
            }
            if kind == "--repeat" {
                r.repeat = value.parse().expect("invalid repetition length");
                assert!((2..=44).contains(&r.repeat));
                continue;
            }
            let words = match kind {
                "--prefix" => &mut r.prefix,
                "--suffix" => &mut r.suffix,
                _ => panic!("unknown option {kind}"),
            };
            for word in value.split(',') {
                assert!(
                    !word.is_empty() && word.len() <= 44 && word.bytes().all(|b| ABC.contains(&b)),
                    "invalid Base58 rule: {word}"
                );
                words.insert(word.into());
            }
        }
        if r.same > 0 {
            let mut dictionary = Self::default();
            dictionary.load(include_str!("../dictionaries/vanity.txt"));
            for arg in flags {
                if let Some(path) = arg.strip_prefix("--dict=") {
                    dictionary
                        .load(&std::fs::read_to_string(path).expect("cannot read dictionary"));
                }
            }
            r.same_words = dictionary.prefix;
        }
        assert!(r.prefix.len() + r.suffix.len() <= 1024, "too many rules");
        r
    }
    fn load(&mut self, text: &str) {
        for word in text
            .lines()
            .flat_map(|line| line.split('#').next().unwrap().split_whitespace())
        {
            let token = word.trim_start_matches('~');
            assert!((1..=44).contains(&token.len()), "invalid rule: {word}");
            let mut variants = vec![String::new()];
            for b in token.bytes() {
                let mut chars = vec![b];
                if word.starts_with('~') && b.is_ascii_alphabetic() {
                    chars = vec![b.to_ascii_lowercase(), b.to_ascii_uppercase()];
                }
                chars.retain(|ch| ABC.contains(ch));
                assert!(!chars.is_empty(), "invalid Base58 rule: {word}");
                assert!(
                    variants.len() * chars.len() <= 512,
                    "too many variants: {word}"
                );
                variants = variants
                    .iter()
                    .flat_map(|base| chars.iter().map(move |&ch| format!("{base}{}", ch as char)))
                    .collect();
            }
            self.prefix.extend(variants.iter().cloned());
            self.suffix.extend(variants);
            assert!(
                self.prefix.len() + self.suffix.len() <= 1024,
                "too many rules"
            );
        }
    }
    pub fn active(&self) -> bool {
        self.extremes
            || !self.counts.is_empty()
            || self.same > 0
            || self.repeat > 0
            || !self.prefix.is_empty()
            || !self.suffix.is_empty()
    }
    pub fn labels(&self, addr: &str) -> Vec<String> {
        let mut v = Vec::new();
        if self.same > 0 {
            if let Some(k) = (self.same..=addr.len() / 2).rev().find(|&k| {
                let w = &addr[..k];
                addr.ends_with(w)
                    && (w.as_bytes().iter().all(|&b| b == w.as_bytes()[0])
                        || self.same_words.contains(w)
                        || (k > 4
                            && k % 2 == 0
                            && self.same_words.contains(&w[..4])
                            && w.as_bytes()
                                .chunks_exact(2)
                                .all(|x| x == &w.as_bytes()[..2])))
            }) {
                v.push(format!("same:{}", &addr[..k]));
            }
        }
        for (front, words, name) in [
            (true, &self.prefix, "prefix"),
            (false, &self.suffix, "suffix"),
        ] {
            if self.repeat != 0 {
                let bytes = addr.as_bytes();
                let (ch, n) = if front {
                    (
                        bytes[0],
                        bytes.iter().take_while(|&&x| x == bytes[0]).count(),
                    )
                } else {
                    let ch = *bytes.last().unwrap();
                    (ch, bytes.iter().rev().take_while(|&&x| x == ch).count())
                };
                if n >= self.repeat && (front || n >= self.min_suffix) {
                    v.push(format!("{name}:{}x{n}", ch as char));
                }
            }
            for w in words {
                if if front {
                    addr.starts_with(w)
                } else {
                    addr.ends_with(w)
                } {
                    if self.repeat > 0
                        && w.len() >= self.repeat
                        && w.bytes().all(|x| x == w.as_bytes()[0])
                    {
                        continue;
                    }
                    if front || w.len() >= self.min_suffix {
                        v.push(format!("{name}:{w}"));
                    }
                    // Extend known repeated pairs only after the GPU has selected a candidate.
                    if w.len() == 4 && w[..2] == w[2..] && w.as_bytes()[0] != w.as_bytes()[1] {
                        let pair = &w[..2];
                        let mut n = 2;
                        while (n + 1) * 2 <= addr.len() {
                            let i = if front {
                                2 * n
                            } else {
                                addr.len() - 2 * (n + 1)
                            };
                            if &addr[i..i + 2] != pair {
                                break;
                            }
                            n += 1;
                        }
                        if n > 2 {
                            let long = pair.repeat(n);
                            if (front || long.len() >= self.min_suffix) && !words.contains(&long) {
                                v.push(format!("{name}:{long}"));
                            }
                        }
                    }
                }
            }
        }
        if !self.counts.is_empty() {
            let mut freq = [0u8; 128];
            for ch in addr.bytes() {
                freq[ch as usize] += 1;
            }
            for (&ch, &threshold) in ABC.iter().zip(&self.counts) {
                let n = freq[ch as usize];
                if n >= threshold {
                    v.push(format!("count:{}x{n}", ch as char));
                }
            }
        }
        if self.extremes {
            let width: usize = addr
                .bytes()
                .map(|x| WIDTH[ABC.iter().position(|&ch| ch == x).unwrap()] as usize)
                .sum();
            if width <= 746 || width >= 1283 {
                v.push(format!("width:{width}"));
            }
            if addr.len() <= 41 {
                v.push(format!("short:{}", addr.len()));
            }
        }
        v
    }
    pub fn trie(&self) -> Vec<[u32; 59]> {
        let mut nodes = vec![[0; 59]; 2];
        for (root, words) in [&self.prefix, &self.suffix].iter().enumerate() {
            for word in words.iter() {
                let mut digits = pattern(word);
                if root == 1 {
                    digits[..word.len()].reverse();
                }
                let mut at = root;
                for &d in &digits[..word.len()] {
                    let i = d as usize;
                    if nodes[at][i] == 0 {
                        nodes[at][i] = nodes.len() as u32;
                        nodes.push([0; 59]);
                    }
                    at = nodes[at][i] as usize;
                }
                nodes[at][58] = 1;
            }
        }
        nodes
    }
}
#[test]
fn lowercase_collection() {
    let r = Rules::parse(&["--collect".into()]);
    assert_eq!(r.labels("akbot2345aaaa"), ["prefix:akbot", "suffix:ax4"]);
    assert_eq!(r.labels("aaaa2345akbot"), ["prefix:ax4", "suffix:akbot"]);
}

#[test]
fn labels() {
    let r = Rules::parse(&["--collect".into(), "--suffix=bot,akbot".into()]);
    assert_eq!(
        r.labels("aaaaaakbot"),
        ["prefix:ax6", "suffix:akbot", "suffix:bot"]
    );
    assert_eq!(r.labels("AKBoT1111"), ["prefix:AKBoT", "suffix:1x4"]);
    assert_eq!(r.labels("AAAApump"), ["prefix:Ax4", "suffix:pump"]);
    assert!(r.labels("AaAa").is_empty());
    for word in [
        "nono", "bobo", "popo", "zozo", "meme", "akbot", "AkBot", "AKBoT",
    ] {
        assert!(r.prefix.contains(word) && r.suffix.contains(word));
    }
    assert!(!r.prefix.contains("AKBOT"));
}
// For nonzero first byte, a 32-byte key has either 43 or 44 Base58 digits.
// Cover both widths by projecting [d*58^(n-4),(d+1)*58^(n-4)) onto the high
// 24 bits. Keep both partially intersected buckets. No floating-point rounding.
fn bucket(d: u32, n: usize) -> usize {
    let mut limbs = [0u32; 9];
    limbs[0] = d;
    for _ in 4..n {
        let mut carry = 0u64;
        for x in &mut limbs {
            let product = u64::from(*x) * 58 + carry;
            *x = product as u32;
            carry = product >> 32;
        }
    }
    if limbs[8] != 0 {
        1 << 24
    } else {
        (limbs[7] >> 8) as usize
    }
}
pub const HEAD_WORDS: usize = (1 << 24) / 32;
pub const TAIL_WORDS: usize = 11316496usize.div_ceil(32);
fn index4(s: &str) -> u32 {
    s.bytes().fold(0, |v, b| {
        v * 58 + ABC.iter().position(|&x| x == b).unwrap() as u32
    })
}
impl Rules {
    pub fn bitmap(&self) -> Vec<u32> {
        assert!(
            self.repeat == 0 || self.repeat >= 4,
            "byte filter requires repetition >=4"
        );
        let mut mask = vec![0u32; HEAD_WORDS + TAIL_WORDS];
        let (front, back) = mask.split_at_mut(HEAD_WORDS);
        let mut head = |d| {
            for len in [43, 44] {
                let hi = bucket(d + 1, len).min((1 << 24) - 1);
                for bit in bucket(d, len)..=hi {
                    front[bit / 32] |= 1 << (bit % 32);
                }
            }
        };
        let mut tail = |d: u32| {
            back[d as usize / 32] |= 1 << (d % 32);
        };
        for word in &self.prefix {
            assert!(word.len() >= 4, "byte filter needs four digits");
            if !word.starts_with('1') {
                head(index4(&word[..4]));
            }
        }
        for word in &self.suffix {
            assert!(word.len() >= 4, "byte filter needs four digits");
            tail(index4(&word[word.len() - 4..]));
        }
        if self.repeat > 0 {
            for digit in 0..58 {
                let d = digit * (58 * 58 * 58 + 58 * 58 + 58 + 1);
                if digit != 0 {
                    head(d);
                }
                tail(d);
            }
        }
        mask
    }
}

// Only restrict persistence when explicitly requested. Preserve all primary hits.
pub fn rare(tags: &[String]) -> bool {
    tags.iter().any(|tag| {
        if tag.starts_with("count:") || tag.starts_with("width:") || tag.starts_with("short:") {
            return true;
        }
        let Some((_, s)) = tag.split_once(':') else {
            return tag == "primary";
        };
        if let Some(rest) = s.get(2..).filter(|_| s.as_bytes()[1] == b'x') {
            if let Ok(n) = rest.parse::<usize>() {
                if n <= 44 {
                    return n >= 6 || (n >= 4 && matches!(s.as_bytes()[0], b'a' | b'A' | b'1'));
                }
            }
        }
        s.len() >= 6 || s.eq_ignore_ascii_case("akbot")
    })
}
#[test]
fn longer_pairs() {
    let r = Rules::parse(&["--collect".into()]);
    for (a, b) in [
        ("bobobo", "nononono"),
        ("nononono", "bobobo"),
        ("zozozo", "memememe"),
    ] {
        let tags = r.labels(&format!("{a}239{b}"));
        assert!(tags.contains(&format!("prefix:{a}")));
        assert!(tags.contains(&format!("suffix:{b}")));
        assert!(rare(&tags));
    }
    for a in [
        "aaaa234",
        "234AAAA",
        "1111234",
        "akbot234",
        "234AkBot",
        "234bbbbbb",
        "234bobobo",
        "nononono234",
    ] {
        assert!(rare(&r.labels(a)));
    }
    assert!(!rare(&r.labels("bobo234nono")));
}

#[test]
fn suffix_minimum() {
    let r = Rules::parse(&["--collect".into(), "--min-suffix=5".into()]);
    for s in ["234bobo", "234aaaa", "234pump", "2341111"] {
        assert!(r.labels(s).is_empty());
    }
    for s in [
        "234bobobo",
        "234nononono",
        "234aaaaa",
        "234akbot",
        "23411111",
        "aaaa234",
        "pump234",
    ] {
        assert!(!r.labels(s).is_empty());
    }
    assert_eq!(r.labels("bobo234nono"), ["prefix:bobo"]);
    assert_eq!(r.labels("234bobobo"), ["suffix:bobobo"]);
}

#[test]
fn independent_borders() {
    let r = Rules::parse(&["--same-ends".into(), "--min-suffix=5".into()]);
    for w in [
        "bobo", "nono", "aaaa", "8888", "akbot", "bobobo", "nononono", "1111", "popo", "LoLo",
        "1o1o", "pump",
    ] {
        assert_eq!(r.labels(&format!("{w}23{w}")), [format!("same:{w}")]);
    }
    assert!(r.labels("8FEWDa238FEWDa").is_empty());
    assert!(r.labels("aBCdE23aBCdE").is_empty());
    assert!(r.labels("bobo23BobO").is_empty());
    assert!(r.labels("abcd23dcba").is_empty());
}

#[test]
fn every_repeated_border() {
    let rules = Rules::parse(&["--same-ends".into(), "--repeat=7".into()]);
    assert_eq!(ABC.len(), 58);
    for &ch in ABC {
        for n in 4..=22 {
            let word = (ch as char).to_string().repeat(n);
            let middle = if ch == b'2' { "3" } else { "2" };
            let addr = format!("{word}{}{word}", middle.repeat(44 - 2 * n));
            assert_eq!(rules.labels(&addr)[0], format!("same:{word}"));
        }
    }
    assert!(rules.labels("bbbb1234cccc").is_empty());
    assert!(rules.labels("bbbb1234BBBB").is_empty());
    assert_eq!(rules.labels("bbbbbbbb1234"), ["prefix:bx8"]);
    assert_eq!(rules.labels("abc2222222"), ["suffix:2x7"]);
    assert_eq!(rules.labels("cccccccc21cccc"), ["same:cccc", "prefix:cx8"]);
}

#[test]
fn count_anywhere() {
    let r = Rules::parse(&["--count=14".into(), "--count=mw:12".into()]);
    assert_eq!(r.labels(&"mA".repeat(12)), ["count:mx12"]);
    assert!(r.labels(&"mM".repeat(11)).is_empty());
    assert_eq!(r.labels(&"wB".repeat(14)), ["count:Bx14", "count:wx14"]);
    assert!(r.labels(&"aB".repeat(13)).is_empty());
}

#[test]
fn extremes() {
    let r = Rules::parse(&["--extremes".into()]);
    assert_eq!(r.labels(&"m".repeat(44)), ["width:1452"]);
    assert_eq!(r.labels(&"i".repeat(44)), ["width:396"]);
    assert_eq!(r.labels(&"1".repeat(41)), ["short:41"]);
    assert!(r.labels(&"1".repeat(42)).is_empty());
}
