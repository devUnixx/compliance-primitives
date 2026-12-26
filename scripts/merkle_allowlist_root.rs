//! merkle_allowlist_root.rs
//!
//! Builds a Merkle allowlist root from a CSV of holder addresses and emits
//! per-address inclusion proofs.
//!
//! Usage:
//!   merkle_allowlist_root --input holders.csv [--output proofs.json]
//!
//! Input format:
//!   - One StrKey address per line.
//!   - An optional header line (any line that is not a valid StrKey address is
//!     treated as a header/comment and skipped).
//!   - Blank lines and duplicate addresses are ignored.
//!
//! Hashing:
//!   - Leaf:  sha256(0x00 || address_strkey_ascii)
//!   - Node:  sha256(0x01 || lo || hi) where lo/hi are the lexicographically
//!            sorted pair of child hashes.
//!   - Unpaired nodes at a level are promoted unchanged to the next level.
//!
//! Output format (JSON):
//!   {
//!     "root": "<64 hex chars>",
//!     "leaf_count": <n>,
//!     "proofs": [
//!       { "address": "<strkey>", "proof": ["<64 hex chars>", ...] },
//!       ...
//!     ]
//!   }
//!
//! Proofs are ordered from the leaf upward (sibling at the lowest level first).

use std::collections::BTreeMap;
use std::env;
use std::fs;
use std::io::{self, Write};
use std::path::PathBuf;
use std::process;

/// Maximum number of sibling hashes allowed in a proof.
const MAX_MERKLE_PROOF_LEN: usize = 32;

/// Domain separation prefixes.
const LEAF_PREFIX: u8 = 0x00;
const NODE_PREFIX: u8 = 0x01;

/// Minimal SHA-256 implementation (FIPS 180-4) to avoid external dependencies.
mod sha256 {
    const K: [u32; 64] = [
        0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4,
        0xab1c5ed5, 0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe,
        0x9bdc06a7, 0xc19bf174, 0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f,
        0x4a7484aa, 0x5cb0a9dc, 0x76f988da, 0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7,
        0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967, 0x27b70a85, 0x2e1b2138, 0x4d2c6dfc,
        0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85, 0xa2bfe8a1, 0xa81a664b,
        0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070, 0x19a4c116,
        0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
        0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7,
        0xc67178f2,
    ];

    pub fn digest(data: &[u8]) -> [u8; 32] {
        let mut h: [u32; 8] = [
            0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab,
            0x5be0cd19,
        ];

        let bit_len = (data.len() as u64).wrapping_mul(8);
        let mut msg = data.to_vec();
        msg.push(0x80);
        while msg.len() % 64 != 56 {
            msg.push(0x00);
        }
        msg.extend_from_slice(&bit_len.to_be_bytes());

        for chunk in msg.chunks_exact(64) {
            let mut w = [0u32; 64];
            for i in 0..16 {
                w[i] = u32::from_be_bytes([
                    chunk[i * 4],
                    chunk[i * 4 + 1],
                    chunk[i * 4 + 2],
                    chunk[i * 4 + 3],
                ]);
            }
            for i in 16..64 {
                let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
                let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
                w[i] = w[i - 16]
                    .wrapping_add(s0)
                    .wrapping_add(w[i - 7])
                    .wrapping_add(s1);
            }

            let mut a = h[0];
            let mut b = h[1];
            let mut c = h[2];
            let mut d = h[3];
            let mut e = h[4];
            let mut f = h[5];
            let mut g = h[6];
            let mut hh = h[7];

            for i in 0..64 {
                let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
                let ch = (e & f) ^ ((!e) & g);
                let temp1 = hh
                    .wrapping_add(s1)
                    .wrapping_add(ch)
                    .wrapping_add(K[i])
                    .wrapping_add(w[i]);
                let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
                let maj = (a & b) ^ (a & c) ^ (b & c);
                let temp2 = s0.wrapping_add(maj);

                hh = g;
                g = f;
                f = e;
                e = d.wrapping_add(temp1);
                d = c;
                c = b;
                b = a;
                a = temp1.wrapping_add(temp2);
            }

            h[0] = h[0].wrapping_add(a);
            h[1] = h[1].wrapping_add(b);
            h[2] = h[2].wrapping_add(c);
            h[3] = h[3].wrapping_add(d);
            h[4] = h[4].wrapping_add(e);
            h[5] = h[5].wrapping_add(f);
            h[6] = h[6].wrapping_add(g);
            h[7] = h[7].wrapping_add(hh);
        }

        let mut out = [0u8; 32];
        for (i, word) in h.iter().enumerate() {
            out[i * 4..i * 4 + 4].copy_from_slice(&word.to_be_bytes());
        }
        out
    }
}

fn hex_encode(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut s = String::with_capacity(bytes.len() * 2);
    for &b in bytes {
        s.push(HEX[(b >> 4) as usize] as char);
        s.push(HEX[(b & 0x0f) as usize] as char);
    }
    s
}

/// Validates that a string looks like a Stellar StrKey address.
///
/// StrKey addresses are base32-encoded (RFC 4648, uppercase, no padding) and
/// start with a version byte prefix: `G` for accounts, `M` for muxed accounts,
/// `C` for contracts. We accept `G`, `M`, and `C` prefixes and require the
/// remainder to be valid base32 characters.
fn is_strkey_address(s: &str) -> bool {
    if s.is_empty() {
        return false;
    }
    let bytes = s.as_bytes();
    let first = bytes[0];
    if first != b'G' && first != b'M' && first != b'C' {
        return false;
    }
    // StrKey payloads are base32 uppercase letters and digits 2-7.
    bytes.iter().all(|&b| {
        b.is_ascii_uppercase() || (b >= b'2' && b <= b'7')
    })
}

fn leaf_hash(address: &str) -> [u8; 32] {
    let mut buf = Vec::with_capacity(1 + address.len());
    buf.push(LEAF_PREFIX);
    buf.extend_from_slice(address.as_bytes());
    sha256::digest(&buf)
}

fn node_hash(a: &[u8; 32], b: &[u8; 32]) -> [u8; 32] {
    let (lo, hi) = if a <= b { (a, b) } else { (b, a) };
    let mut buf = Vec::with_capacity(1 + 32 + 32);
    buf.push(NODE_PREFIX);
    buf.extend_from_slice(lo);
    buf.extend_from_slice(hi);
    sha256::digest(&buf)
}

struct Tree {
    /// Levels of the tree, level 0 = leaves.
    levels: Vec<Vec<[u8; 32]>>,
}

impl Tree {
    fn build(leaves: Vec<[u8; 32]>) -> Self {
        let mut levels: Vec<Vec<[u8; 32]>> = Vec::new();
        if leaves.is_empty() {
            return Tree { levels };
        }
        levels.push(leaves);
        loop {
            let current = levels.last().unwrap();
            if current.len() <= 1 {
                break;
            }
            let mut next = Vec::with_capacity((current.len() + 1) / 2);
            let mut i = 0;
            while i < current.len() {
                if i + 1 < current.len() {
                    next.push(node_hash(&current[i], &current[i + 1]));
                } else {
                    // Promote unpaired node unchanged.
                    next.push(current[i]);
                }
                i += 2;
            }
            levels.push(next);
        }
        Tree { levels }
    }

    fn root(&self) -> Option<[u8; 32]> {
        self.levels.last().and_then(|l| l.first().copied())
    }

    /// Returns the proof for the leaf at `index`, ordered leaf-upward.
    fn proof(&self, mut index: usize) -> Vec<[u8; 32]> {
        let mut proof = Vec::new();
        for level in 0..self.levels.len().saturating_sub(1) {
            let nodes = &self.levels[level];
            let sibling_index = if index % 2 == 0 { index + 1 } else { index - 1 };
            if sibling_index < nodes.len() {
                proof.push(nodes[sibling_index]);
            }
            // If no sibling (unpaired node promoted), nothing is added.
            index /= 2;
        }
        proof
    }
}

fn json_escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out
}

struct Args {
    input: PathBuf,
    output: Option<PathBuf>,
}

fn parse_args() -> Result<Args, String> {
    let mut input: Option<PathBuf> = None;
    let mut output: Option<PathBuf> = None;

    let mut args = env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--input" | "-i" => {
                let v = args.next().ok_or("--input requires a value")?;
                input = Some(PathBuf::from(v));
            }
            "--output" | "-o" => {
                let v = args.next().ok_or("--output requires a value")?;
                output = Some(PathBuf::from(v));
            }
            "--help" | "-h" => {
                println!(
                    "Usage: merkle_allowlist_root --input <holders.csv> [--output <proofs.json>]"
                );
                process::exit(0);
            }
            other => {
                if other.starts_with('-') {
                    return Err(format!("unknown flag: {}", other));
                }
                if input.is_none() {
                    input = Some(PathBuf::from(other));
                } else {
                    return Err(format!("unexpected argument: {}", other));
                }
            }
        }
    }

    let input = input.ok_or("missing required --input <holders.csv>")?;
    Ok(Args { input, output })
}

fn main() {
    if let Err(e) = run() {
        eprintln!("error: {}", e);
        process::exit(1);
    }
}

fn run() -> Result<(), String> {
    let args = parse_args()?;

    let contents = fs::read_to_string(&args.input)
        .map_err(|e| format!("failed to read {}: {}", args.input.display(), e))?;

    // Parse addresses: skip blank lines, header lines, and duplicates.
    // Use a BTreeMap to keep deterministic ordering and deduplicate.
    let mut addresses: BTreeMap<String, ()> = BTreeMap::new();
    for (lineno, raw_line) in contents.lines().enumerate() {
        let line = raw_line.trim();
        if line.is_empty() {
            continue;
        }
        // Strip optional surrounding quotes.
        let line = line.trim_matches('"');
        if !is_strkey_address(line) {
            // Treat as header/comment; only warn if it's not the first line.
            if lineno > 0 {
                eprintln!(
                    "warning: line {} is not a valid StrKey address, skipping: {}",
                    lineno + 1,
                    line
                );
            }
            continue;
        }
        addresses.insert(line.to_string(), ());
    }

    if addresses.is_empty() {
        return Err("no valid addresses found in input".to_string());
    }

    let ordered: Vec<String> = addresses.keys().cloned().collect();
    let leaves: Vec<[u8; 32]> = ordered.iter().map(|a| leaf_hash(a)).collect();

    let tree = Tree::build(leaves);
    let root = tree.root().ok_or("failed to compute root")?;

    // Build proofs and validate length.
    let mut proofs: Vec<(String, Vec<[u8; 32]>)> = Vec::with_capacity(ordered.len());
    for (i, addr) in ordered.iter().enumerate() {
        let proof = tree.proof(i);
        if proof.len() > MAX_MERKLE_PROOF_LEN {
            return Err(format!(
                "proof for {} has length {} exceeding MAX_MERKLE_PROOF_LEN ({})",
                addr,
                proof.len(),
                MAX_MERKLE_PROOF_LEN
            ));
        }
        proofs.push((addr.clone(), proof));
    }

    // Serialize JSON output.
    let mut out = String::new();
    out.push_str("{\n");
    out.push_str(&format!("  \"root\": \"{}\",\n", hex_encode(&root)));
    out.push_str(&format!("  \"leaf_count\": {},\n", ordered.len()));
    out.push_str("  \"proofs\": [\n");
    for (idx, (addr, proof)) in proofs.iter().enumerate() {
        out.push_str("    {\n");
        out.push_str(&format!("      \"address\": \"{}\",\n", json_escape(addr)));
        out.push_str("      \"proof\": [");
        for (j, h) in proof.iter().enumerate() {
            if j > 0 {
                out.push_str(", ");
            }
            out.push_str(&format!("\"{}\"", hex_encode(h)));
        }
        out.push_str("]\n");
        if idx + 1 < proofs.len() {
            out.push_str("    },\n");
        } else {
            out.push_str("    }\n");
        }
    }
    out.push_str("  ]\n");
    out.push_str("}\n");

    match args.output {
        Some(path) => {
            fs::write(&path, out)
                .map_err(|e| format!("failed to write {}: {}", path.display(), e))?;
            eprintln!(
                "wrote root {} and {} proofs to {}",
                hex_encode(&root),
                proofs.len(),
                path.display()
            );
        }
        None => {
            let stdout = io::stdout();
            let mut handle = stdout.lock();
            handle
                .write_all(out.as_bytes())
                .map_err(|e| format!("failed to write stdout: {}", e))?;
        }
    }

    Ok(())
}