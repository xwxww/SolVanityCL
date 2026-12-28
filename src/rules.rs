//! The GPU gets two flat tries. The CPU independently rechecks every rule.
use super::{pattern, ABC};
use std::collections::BTreeSet;

#[derive(Default)]
pub struct Rules {
    pub repeat: usize,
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
            if flag == "--collect" {
                continue;
            }
            let (kind, value) = flag
                .split_once('=')
                .expect("expected --collect, --repeat=N, --prefix=... or --suffix=...");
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
        self.repeat > 0 || !self.prefix.is_empty() || !self.suffix.is_empty()
    }
    pub fn labels(&self, addr: &str) -> Vec<String> {
        let mut v = Vec::new();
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
                if n >= self.repeat {
                    v.push(format!("{name}:{}x{n}", ch as char));
                }
            }
            for w in words {
                if if front {
                    addr.starts_with(w)
                } else {
                    addr.ends_with(w)
                } {
                    v.push(format!("{name}:{w}"));
                }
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
