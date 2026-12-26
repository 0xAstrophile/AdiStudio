//! Verified self-update: check GitHub Releases, compare versions,
//! download the Setup asset and only hand it to the installer after
//! its SHA256 matches the release's SHA256SUMS.txt. An unverified or
//! mismatched download is deleted and reported, never executed.

use std::path::PathBuf;

pub const CURRENT_VERSION: &str = env!("CARGO_PKG_VERSION");
pub const RELEASES_API_PATH: &str = "/repos/0xAstrophile/AdiStudio/releases/latest";
/// Separate download caps: the release JSON uses the platform client's
/// 8 MiB cap, SHA256SUMS.txt is tiny, and the installer streams to a
/// file under a 64 MiB cap (current installer ~18.6 MiB). Before
/// 1.0.11 the installer went through the 8 MiB JSON path and every
/// update failed with "Platform response too large".
pub const SUMS_CAP_BYTES: u64 = 64 * 1024;
pub const INSTALLER_CAP_BYTES: u64 = 64 * 1024 * 1024;

#[derive(Clone, Debug, PartialEq)]
pub struct ReleaseInfo {
    pub tag: String,
    pub version: String,
    pub setup_url: String,
    pub setup_name: String,
    pub sums_url: String,
    pub html_url: String,
}

pub fn parse_version(v: &str) -> Vec<u64> {
    v.trim()
        .trim_start_matches('v')
        .split(|c: char| c == '.' || c == '-' || c == '+')
        .filter_map(|p| p.parse::<u64>().ok())
        .collect()
}

/// true when `candidate` is strictly newer than `current`.
pub fn is_newer(candidate: &str, current: &str) -> bool {
    let a = parse_version(candidate);
    let b = parse_version(current);
    for i in 0..a.len().max(b.len()) {
        let x = a.get(i).copied().unwrap_or(0);
        let y = b.get(i).copied().unwrap_or(0);
        if x != y {
            return x > y;
        }
    }
    false
}

pub fn parse_release_json(json: &serde_json::Value) -> Result<ReleaseInfo, String> {
    let tag = json["tag_name"]
        .as_str()
        .ok_or("release has no tag")?
        .to_owned();
    let mut setup_url = String::new();
    let mut setup_name = String::new();
    let mut sums_url = String::new();
    if let Some(assets) = json["assets"].as_array() {
        for a in assets {
            let name = a["name"].as_str().unwrap_or("");
            let url = a["browser_download_url"].as_str().unwrap_or("");
            if name == "AdiStudio-Setup.exe" {
                setup_url = url.to_owned();
                setup_name = name.to_owned();
            } else if name == "SHA256SUMS.txt" {
                sums_url = url.to_owned();
            }
        }
    }
    if setup_url.is_empty() {
        return Err("latest release has no AdiStudio-Setup.exe asset".into());
    }
    Ok(ReleaseInfo {
        version: tag.trim_start_matches('v').to_owned(),
        tag,
        setup_url,
        setup_name,
        sums_url,
        html_url: json["html_url"].as_str().unwrap_or("").to_owned(),
    })
}

/// Parse `SHA256SUMS.txt` content, return expected hash for `name`.
pub fn expected_hash(sums: &str, name: &str) -> Option<String> {
    for line in sums.lines() {
        let mut parts = line.split_whitespace();
        let hash = parts.next()?;
        let file = parts.next().unwrap_or("").trim_start_matches('*');
        if file == name && hash.len() == 64 && hash.chars().all(|c| c.is_ascii_hexdigit()) {
            return Some(hash.to_lowercase());
        }
    }
    None
}

pub fn verify_bytes(bytes: &[u8], expected_hex: &str) -> bool {
    sha256_hex(bytes) == expected_hex.to_lowercase()
}

// ---- SHA-256 (own implementation, FIPS 180-4; test vectors below) ----
const K: [u32; 64] = [
    0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4, 0xab1c5ed5,
    0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe, 0x9bdc06a7, 0xc19bf174,
    0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f, 0x4a7484aa, 0x5cb0a9dc, 0x76f988da,
    0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7, 0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967,
    0x27b70a85, 0x2e1b2138, 0x4d2c6dfc, 0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85,
    0xa2bfe8a1, 0xa81a664b, 0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070,
    0x19a4c116, 0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
    0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7, 0xc67178f2,
];

/// Incremental SHA-256 so a streamed installer is hashed while it is
/// written, never held whole in memory.
/// Minisign public key for release signatures (docs/SIGNING.md).
/// Empty until the maintainer generates a keypair offline; while
/// empty the updater verifies SHA256 only and says so.
pub const UPDATE_PUBKEY: &str = "";

pub struct Sha256 {
    h: [u32; 8],
    buf: [u8; 64],
    buf_len: usize,
    total: u64,
}

impl Sha256 {
    pub fn new() -> Self {
        Self {
            h: [
                0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c,
                0x1f83d9ab, 0x5be0cd19,
            ],
            buf: [0u8; 64],
            buf_len: 0,
            total: 0,
        }
    }

    fn compress(h: &mut [u32; 8], chunk: &[u8]) {
        debug_assert_eq!(chunk.len(), 64);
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
        let (mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut hh) =
            (h[0], h[1], h[2], h[3], h[4], h[5], h[6], h[7]);
        for i in 0..64 {
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let ch = (e & f) ^ ((!e) & g);
            let t1 = hh
                .wrapping_add(s1)
                .wrapping_add(ch)
                .wrapping_add(K[i])
                .wrapping_add(w[i]);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let maj = (a & b) ^ (a & c) ^ (b & c);
            let t2 = s0.wrapping_add(maj);
            hh = g;
            g = f;
            f = e;
            e = d.wrapping_add(t1);
            d = c;
            c = b;
            b = a;
            a = t1.wrapping_add(t2);
        }
        for (i, v) in [a, b, c, d, e, f, g, hh].iter().enumerate() {
            h[i] = h[i].wrapping_add(*v);
        }
    }

    pub fn update(&mut self, mut data: &[u8]) {
        self.total = self.total.wrapping_add(data.len() as u64);
        if self.buf_len > 0 {
            let want = (64 - self.buf_len).min(data.len());
            self.buf[self.buf_len..self.buf_len + want].copy_from_slice(&data[..want]);
            self.buf_len += want;
            data = &data[want..];
            if self.buf_len == 64 {
                let block = self.buf;
                Self::compress(&mut self.h, &block);
                self.buf_len = 0;
            }
        }
        while data.len() >= 64 {
            Self::compress(&mut self.h, &data[..64]);
            data = &data[64..];
        }
        if !data.is_empty() {
            self.buf[..data.len()].copy_from_slice(data);
            self.buf_len = data.len();
        }
    }

    pub fn finalize_hex(mut self) -> String {
        let bit_len = self.total.wrapping_mul(8);
        // Padding must not count toward total; feed bytes manually.
        let mut pad = vec![0x80u8];
        while (self.buf_len + pad.len()) % 64 != 56 {
            pad.push(0);
        }
        pad.extend_from_slice(&bit_len.to_be_bytes());
        let saved = self.total;
        self.update(&pad);
        self.total = saved;
        debug_assert_eq!(self.buf_len, 0);
        self.h.iter().map(|v| format!("{v:08x}")).collect()
    }
}

impl std::io::Write for Sha256 {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.update(buf);
        Ok(buf.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// Writer that tees bytes to a file and the running hash together.
struct TeeWriter<'a> {
    file: std::fs::File,
    hasher: &'a mut Sha256,
}
impl std::io::Write for TeeWriter<'_> {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        let n = self.file.write(buf)?;
        self.hasher.update(&buf[..n]);
        Ok(n)
    }
    fn flush(&mut self) -> std::io::Result<()> {
        self.file.flush()
    }
}

pub fn sha256_hex(data: &[u8]) -> String {
    let mut h = Sha256::new();
    h.update(data);
    h.finalize_hex()
}

/// Split an https URL into (host, path). Host may carry no port;
/// GitHub asset URLs never do.
fn split_https(url: &str) -> Result<(String, String), String> {
    let rest = url
        .strip_prefix("https://")
        .ok_or_else(|| format!("update URL is not https: {url}"))?;
    Ok(match rest.split_once('/') {
        Some((h, p)) => (h.to_owned(), format!("/{p}")),
        None => (rest.to_owned(), "/".into()),
    })
}

/// Stream `url` (https, follows redirects to the asset CDN) into
/// `out` under a hard byte cap. Returns bytes written.
fn download_to(url: &str, max_bytes: u64, out: &mut dyn std::io::Write) -> Result<u64, String> {
    let mut current = url.to_owned();
    for _ in 0..4 {
        let (host, path) = split_https(&current)?;
        let outcome = crate::platform::https_download(
            &host,
            &path,
            &[("Accept".into(), "application/octet-stream".into())],
            max_bytes,
            out,
        )?;
        if (300..400).contains(&outcome.status) {
            if let Some(loc) = outcome.headers.get("location") {
                current = loc.clone();
                continue;
            }
            return Err(format!("download redirect without Location (HTTP {})", outcome.status));
        }
        if outcome.status != 200 {
            return Err(format!("download failed: HTTP {}", outcome.status));
        }
        return Ok(outcome.bytes_written);
    }
    Err("too many redirects downloading update".into())
}

pub fn check_latest() -> Result<ReleaseInfo, String> {
    let resp = crate::platform::https_request(
        "GET",
        "api.github.com",
        RELEASES_API_PATH,
        &[("Accept".into(), "application/vnd.github+json".into())],
        None,
    )?;
    if resp.status != 200 {
        return Err(format!("GitHub update check failed: HTTP {}", resp.status));
    }
    parse_release_json(&resp.json()?)
}

/// Download + verify the Setup asset, streaming it to a `.part` file
/// while hashing. On success returns the verified installer path in
/// the temp folder; on any mismatch/over-cap/truncation the partial
/// file is removed and an error returned. Never executes anything.
pub fn download_verified_setup(info: &ReleaseInfo) -> Result<PathBuf, String> {
    if info.sums_url.is_empty() {
        return Err("release has no SHA256SUMS.txt; refusing unverified update".into());
    }
    let mut sums_bytes = Vec::new();
    download_to(&info.sums_url, SUMS_CAP_BYTES, &mut sums_bytes)?;
    let sums = String::from_utf8_lossy(&sums_bytes).into_owned();
    let expected = expected_hash(&sums, &info.setup_name)
        .ok_or("SHA256SUMS.txt has no entry for the Setup asset")?;
    let path = std::env::temp_dir().join(format!("AdiStudio-Setup-{}.exe", info.version));
    let part = path.with_extension("exe.part");
    let result = (|| -> Result<String, String> {
        let file = std::fs::File::create(&part)
            .map_err(|e| format!("could not save update: {e}"))?;
        let mut hasher = Sha256::new();
        {
            let mut tee = TeeWriter { file, hasher: &mut hasher };
            download_to(&info.setup_url, INSTALLER_CAP_BYTES, &mut tee)?;
            use std::io::Write as _;
            tee.flush().map_err(|e| format!("could not save update: {e}"))?;
        }
        Ok(hasher.finalize_hex())
    })();
    let actual = match result {
        Ok(a) => a,
        Err(e) => {
            let _ = std::fs::remove_file(&part);
            return Err(e);
        }
    };
    if actual != expected {
        let _ = std::fs::remove_file(&part);
        return Err(format!(
            "SHA256 mismatch for {} (expected {expected}); update refused",
            info.setup_name
        ));
    }
    std::fs::rename(&part, &path).map_err(|e| format!("could not save update: {e}"))?;
    Ok(path)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn sha256_vectors() {
        assert_eq!(
            sha256_hex(b""),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
        assert_eq!(
            sha256_hex(b"abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        assert_eq!(
            sha256_hex(&vec![b'a'; 1_000_000]),
            "cdc76e5c9914fb9281a1c7e284d73e67f1809a48a497200e046d39ccc7112cd0"
        );
    }
    #[test]
    fn sha256_incremental_matches_one_shot() {
        // Streamed installer hashing: odd-sized chunks, >8 MiB total.
        let data: Vec<u8> = (0..(9 * 1024 * 1024 + 37)).map(|i| (i % 251) as u8).collect();
        let mut h = Sha256::new();
        for chunk in data.chunks(65_537) {
            h.update(chunk);
        }
        assert_eq!(h.finalize_hex(), sha256_hex(&data));
        assert!(INSTALLER_CAP_BYTES > 18 * 1024 * 1024);
        assert!(SUMS_CAP_BYTES < INSTALLER_CAP_BYTES);
    }
    #[test]
    fn version_compare() {
        assert!(is_newer("v1.0.4", "1.0.3"));
        assert!(is_newer("1.1.0", "1.0.9"));
        assert!(!is_newer("1.0.3", "1.0.3"));
        assert!(!is_newer("1.0.2", "1.0.3"));
    }
    #[test]
    fn release_parse_and_sums() {
        let json = serde_json::json!({
            "tag_name": "v1.0.4",
            "html_url": "https://github.com/0xAstrophile/AdiStudio/releases/tag/v1.0.4",
            "assets": [
                {"name": "AdiStudio-Setup.exe", "browser_download_url": "https://example.invalid/setup"},
                {"name": "SHA256SUMS.txt", "browser_download_url": "https://example.invalid/sums"}
            ]
        });
        let info = parse_release_json(&json).unwrap();
        assert_eq!(info.version, "1.0.4");
        let sums = format!(
            "{}  AdiStudio-Setup.exe\n{}  other.zip\n",
            "a".repeat(64),
            "b".repeat(64)
        );
        assert_eq!(
            expected_hash(&sums, "AdiStudio-Setup.exe"),
            Some("a".repeat(64))
        );
        assert!(expected_hash(&sums, "missing.exe").is_none());
        assert!(!verify_bytes(b"tampered", &"a".repeat(64)));
    }
}
