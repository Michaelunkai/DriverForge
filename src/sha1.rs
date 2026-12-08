//! Minimal SHA-1 + base64, used only to check the digest the Microsoft Update Catalog publishes
//! (it publishes SHA-1 only). The CAB's Authenticode catalogs are verified separately.
use std::io::Read;
use std::path::Path;

pub fn sha1(data_reader: &mut dyn Read) -> std::io::Result<[u8; 20]> {
    let mut h: [u32; 5] = [0x67452301, 0xEFCDAB89, 0x98BADCFE, 0x10325476, 0xC3D2E1F0];
    let mut buf = vec![0u8; 1 << 16];
    let mut pending: Vec<u8> = Vec::new();
    let mut total: u64 = 0;
    loop {
        let n = data_reader.read(&mut buf)?;
        if n == 0 {
            break;
        }
        total += n as u64;
        pending.extend_from_slice(&buf[..n]);
        let full = pending.len() / 64 * 64;
        for blk in pending[..full].chunks(64) {
            block(&mut h, blk);
        }
        pending.drain(..full);
    }
    pending.push(0x80);
    while pending.len() % 64 != 56 {
        pending.push(0);
    }
    pending.extend_from_slice(&(total * 8).to_be_bytes());
    for blk in pending.chunks(64) {
        block(&mut h, blk);
    }
    let mut out = [0u8; 20];
    for (i, v) in h.iter().enumerate() {
        out[i * 4..i * 4 + 4].copy_from_slice(&v.to_be_bytes());
    }
    Ok(out)
}

fn block(h: &mut [u32; 5], b: &[u8]) {
    let mut w = [0u32; 80];
    for i in 0..16 {
        w[i] = u32::from_be_bytes([b[i * 4], b[i * 4 + 1], b[i * 4 + 2], b[i * 4 + 3]]);
    }
    for i in 16..80 {
        w[i] = (w[i - 3] ^ w[i - 8] ^ w[i - 14] ^ w[i - 16]).rotate_left(1);
    }
    let (mut a, mut bb, mut c, mut d, mut e) = (h[0], h[1], h[2], h[3], h[4]);
    for (i, wi) in w.iter().enumerate() {
        let (f, k) = match i {
            0..=19 => ((bb & c) | (!bb & d), 0x5A827999u32),
            20..=39 => (bb ^ c ^ d, 0x6ED9EBA1),
            40..=59 => ((bb & c) | (bb & d) | (c & d), 0x8F1BBCDC),
            _ => (bb ^ c ^ d, 0xCA62C1D6),
        };
        let t = a.rotate_left(5).wrapping_add(f).wrapping_add(e).wrapping_add(k).wrapping_add(*wi);
        e = d;
        d = c;
        c = bb.rotate_left(30);
        bb = a;
        a = t;
    }
    h[0] = h[0].wrapping_add(a);
    h[1] = h[1].wrapping_add(bb);
    h[2] = h[2].wrapping_add(c);
    h[3] = h[3].wrapping_add(d);
    h[4] = h[4].wrapping_add(e);
}

pub fn b64(d: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut s = String::new();
    for c in d.chunks(3) {
        let n = (c[0] as u32) << 16 | (*c.get(1).unwrap_or(&0) as u32) << 8 | *c.get(2).unwrap_or(&0) as u32;
        s.push(T[(n >> 18) as usize & 63] as char);
        s.push(T[(n >> 12) as usize & 63] as char);
        s.push(if c.len() > 1 { T[(n >> 6) as usize & 63] as char } else { '=' });
        s.push(if c.len() > 2 { T[n as usize & 63] as char } else { '=' });
    }
    s
}

/// Ok(()) when the file's SHA-1 equals the base64 digest published by the Catalog.
pub fn verify_file_b64(path: &Path, expect_b64: &str) -> Result<(), String> {
    let mut f = std::fs::File::open(path).map_err(|e| format!("open: {e}"))?;
    let got = b64(&sha1(&mut f).map_err(|e| format!("read: {e}"))?);
    if got == expect_b64.trim() {
        Ok(())
    } else {
        Err(format!("SHA-1 mismatch (catalog {expect_b64}, file {got})"))
    }
}

/// Pull the digest out of a Candidate component note ("... sha1b64=XYZ").
pub fn digest_from_component(component: &str) -> Option<String> {
    component
        .split(" sha1b64=")
        .nth(1)
        .map(|s| s.split_whitespace().next().unwrap_or("").to_string())
        .filter(|s| !s.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hex(d: &[u8]) -> String {
        d.iter().map(|x| format!("{x:02x}")).collect()
    }

    /// Reader that yields at most `n` bytes per call, to exercise block carry-over.
    struct Trickle<'a>(&'a [u8], usize);
    impl Read for Trickle<'_> {
        fn read(&mut self, out: &mut [u8]) -> std::io::Result<usize> {
            let k = self.1.min(out.len()).min(self.0.len());
            out[..k].copy_from_slice(&self.0[..k]);
            self.0 = &self.0[k..];
            Ok(k)
        }
    }

    #[test]
    fn empty_input() {
        let d = sha1(&mut &b""[..]).unwrap();
        assert_eq!(hex(&d), "da39a3ee5e6b4b0d3255bfef95601890afd80709");
    }

    #[test]
    fn padding_boundary_56_bytes() {
        // FIPS 180-2 two-block vector: padding spills into a second block.
        let m = b"abcdbcdecdefdefgefghfghighijhijkijkljklmklmnlmnomnopnopq";
        assert_eq!(m.len(), 56);
        assert_eq!(hex(&sha1(&mut &m[..]).unwrap()), "84983e441c3bd26ebaae4aa1f95129e5e54670f1");
    }

    #[test]
    fn chunked_reads_match_one_shot() {
        let data: Vec<u8> = (0..1000u32).map(|i| (i * 31 % 251) as u8).collect();
        let whole = sha1(&mut &data[..]).unwrap();
        for step in [1usize, 7, 63, 64, 65, 4096] {
            let got = sha1(&mut Trickle(&data, step)).unwrap();
            assert_eq!(got, whole, "step {step}");
        }
    }

    #[test]
    fn b64_padding_lengths() {
        assert_eq!(b64(b""), "");
        assert_eq!(b64(b"f"), "Zg==");
        assert_eq!(b64(b"fo"), "Zm8=");
        assert_eq!(b64(b"foo"), "Zm9v");
    }

    #[test]
    fn verify_file_roundtrip_and_mismatch() {
        let p = std::env::temp_dir().join(format!("df-sha1-test-{}.bin", std::process::id()));
        std::fs::write(&p, b"abc").unwrap();
        assert!(verify_file_b64(&p, "qZk+NkcGgWq6PiVxeFDCbJzQ2J0=").is_ok());
        assert!(verify_file_b64(&p, " qZk+NkcGgWq6PiVxeFDCbJzQ2J0= ").is_ok());
        let e = verify_file_b64(&p, "AAAA").unwrap_err();
        assert!(e.contains("SHA-1 mismatch"), "{e}");
        let _ = std::fs::remove_file(&p);
        assert!(verify_file_b64(&p, "AAAA").unwrap_err().starts_with("open:"));
    }

    #[test]
    fn digest_note_edge_cases() {
        assert_eq!(digest_from_component("x sha1b64="), None);
        assert_eq!(digest_from_component("x sha1b64=Q1 extra"), Some("Q1".into()));
    }

    #[test]
    fn abc() {
        let d = sha1(&mut &b"abc"[..]).unwrap();
        assert_eq!(d.iter().map(|x| format!("{x:02x}")).collect::<String>(), "a9993e364706816aba3e25717850c26c9cd0d89d");
        assert_eq!(b64(&d), "qZk+NkcGgWq6PiVxeFDCbJzQ2J0=");
    }
    #[test]
    fn long() {
        let data = vec![b'a'; 1_000_000];
        let d = sha1(&mut &data[..]).unwrap();
        assert_eq!(d.iter().map(|x| format!("{x:02x}")).collect::<String>(), "34aa973cd4c4daa4f61eeb2bdbad27316534016f");
    }
    #[test]
    fn digest_note() {
        assert_eq!(digest_from_component("x [y] sha1b64=AbC="), Some("AbC=".into()));
        assert_eq!(digest_from_component("x"), None);
    }
}
