use anyhow::{anyhow, Result};
use base64::Engine as _;
use flate2::read::ZlibDecoder;
use flate2::write::ZlibEncoder;
use flate2::Compression;
use mail_parser::{Encoding, MessageParser, PartType};
use sha2::{Digest, Sha256};
use std::collections::HashSet;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

/// Magic header for zlib-compressed raw RFC 822 blobs stored inline in SQLite.
/// Valid RFC 822 headers are ASCII and never start with a NUL byte, so legacy
/// uncompressed blobs decode transparently without migration downtime.
pub(super) const ZLIB_MAGIC: &[u8; 4] = b"\x00MVZ";

/// Magic header for dehydrated RFC 822 containers whose large MIME parts live in
/// the app-owned content-addressed blob directory (`mailvern.blobs/<xx>/<sha256>`).
pub(super) const BLOB_MAGIC: &[u8; 5] = b"\x00MVB\x01";

/// Minimum raw MIME part size (64 KiB) extracted into content-addressed disk blobs.
/// Smaller messages stay inline in SQLite (`ZLIB_MAGIC`) with zero extra file I/O.
pub(super) const BLOB_PART_MIN_BYTES: usize = 64 * 1024;

/// Safety cap when reading a single content-addressed blob file back from disk.
const MAX_BLOB_FILE_BYTES: u64 = 128 * 1024 * 1024;

const KIND_RAW: u8 = 0;
const KIND_BASE64: u8 = 1;
const FLAG_CRLF: u8 = 1;
const FLAG_TRAILING_NL: u8 = 2;

pub(super) fn compress_raw(raw: &[u8]) -> Vec<u8> {
    if raw.len() < 512 {
        return raw.to_vec();
    }
    let mut enc = ZlibEncoder::new(Vec::with_capacity(raw.len() / 3 + 16), Compression::fast());
    if enc.write_all(raw).is_err() {
        return raw.to_vec();
    }
    let Ok(compressed) = enc.finish() else {
        return raw.to_vec();
    };
    if compressed.len() + ZLIB_MAGIC.len() < raw.len() {
        let mut out = Vec::with_capacity(ZLIB_MAGIC.len() + compressed.len());
        out.extend_from_slice(ZLIB_MAGIC);
        out.extend_from_slice(&compressed);
        out
    } else {
        raw.to_vec()
    }
}

pub(super) fn decompress_raw(stored: &[u8]) -> Vec<u8> {
    if let Some(payload) = stored.strip_prefix(ZLIB_MAGIC) {
        let mut dec = ZlibDecoder::new(payload);
        let mut out = Vec::with_capacity(payload.len().saturating_mul(3));
        if dec.read_to_end(&mut out).is_ok() {
            return out;
        }
    }
    stored.to_vec()
}

fn sha256_bytes(data: &[u8]) -> [u8; 32] {
    let digest = Sha256::digest(data);
    let mut out = [0u8; 32];
    out.copy_from_slice(&digest);
    out
}

fn hex_encode(bytes: &[u8; 32]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(64);
    for &b in bytes {
        out.push(HEX[(b >> 4) as usize] as char);
        out.push(HEX[(b & 0x0f) as usize] as char);
    }
    out
}

fn is_valid_sha256_hex(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

fn encode_base64_layout(decoded: &[u8], line_len: u16, crlf: bool, trailing_nl: bool) -> Vec<u8> {
    let encoded = base64::engine::general_purpose::STANDARD.encode(decoded);
    let raw = encoded.as_bytes();
    let nl: &[u8] = if crlf { b"\r\n" } else { b"\n" };
    if line_len == 0 || raw.is_empty() {
        let mut out = Vec::with_capacity(raw.len() + if trailing_nl { nl.len() } else { 0 });
        out.extend_from_slice(raw);
        if trailing_nl {
            out.extend_from_slice(nl);
        }
        return out;
    }
    let width = line_len as usize;
    let lines = raw.len().div_ceil(width);
    let mut out = Vec::with_capacity(raw.len() + lines * nl.len());
    for (idx, chunk) in raw.chunks(width).enumerate() {
        if idx > 0 {
            out.extend_from_slice(nl);
        }
        out.extend_from_slice(chunk);
    }
    if trailing_nl {
        out.extend_from_slice(nl);
    }
    out
}

/// Attempts to canonicalize a base64-encoded MIME part into its raw decoded bytes plus
/// exact line-wrapping metadata so identical attachments deduplicate across clients while
/// guaranteeing 100% byte-identical RFC 822 reconstruction.
fn detect_base64_layout(slice: &[u8]) -> Option<(Vec<u8>, u16, bool, bool)> {
    if slice.is_empty() {
        return None;
    }
    let (line_len, crlf) = match slice.iter().position(|&b| b == b'\n') {
        Some(pos) => {
            let crlf = pos > 0 && slice[pos - 1] == b'\r';
            let len = if crlf { pos - 1 } else { pos };
            let len_u16 = u16::try_from(len).ok()?;
            if len_u16 == 0 {
                return None;
            }
            (len_u16, crlf)
        }
        None => (0, false),
    };
    let trailing_nl = if crlf {
        slice.ends_with(b"\r\n")
    } else {
        slice.ends_with(b"\n")
    };
    let mut clean = Vec::with_capacity(slice.len());
    for &b in slice {
        match b {
            b'\r' | b'\n' => {}
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'+' | b'/' | b'=' => clean.push(b),
            _ => return None,
        }
    }
    let decoded = base64::engine::general_purpose::STANDARD.decode(&clean).ok()?;
    let reencoded = encode_base64_layout(&decoded, line_len, crlf, trailing_nl);
    if reencoded.as_slice() == slice {
        Some((decoded, line_len, crlf, trailing_nl))
    } else {
        None
    }
}

struct PartRef {
    kind: u8,
    sha256: [u8; 32],
    raw_len: u64,
    line_len: u16,
    flags: u8,
    prefix: Vec<u8>,
}

/// Encoded message body ready for SQLite persistence plus the unique `(sha256, byte_size)`
/// content-addressed blobs referenced on disk.
pub(super) struct EncodedBody {
    pub stored: Vec<u8>,
    pub blobs: Vec<(String, u64)>,
}

/// App-owned content-addressed blob store (`<db>.blobs/<xx>/<sha256>`).
/// Immutable files named by the SHA-256 of their bytes, verified on read.
#[derive(Clone, Debug)]
pub(super) struct BlobStore {
    dir: PathBuf,
}

impl BlobStore {
    pub(super) fn new(db_path: &Path) -> Self {
        Self { dir: db_path.with_extension("blobs") }
    }

    fn path_for(&self, sha256_hex: &str) -> Option<PathBuf> {
        if !is_valid_sha256_hex(sha256_hex) {
            return None;
        }
        Some(self.dir.join(&sha256_hex[..2]).join(sha256_hex))
    }

    /// Writes `data` once under its SHA-256 hex digest using an atomic temp-file rename.
    fn put(&self, data: &[u8]) -> Result<([u8; 32], String, u64)> {
        let digest = sha256_bytes(data);
        let hex = hex_encode(&digest);
        let len = data.len() as u64;
        let dest = self.path_for(&hex).ok_or_else(|| anyhow!("Invalid blob digest"))?;
        if let Ok(meta) = std::fs::metadata(&dest) {
            if meta.is_file() && meta.len() == len {
                return Ok((digest, hex, len));
            }
        }
        let parent = dest.parent().ok_or_else(|| anyhow!("Invalid blob directory"))?;
        std::fs::create_dir_all(parent)?;
        let tmp = parent.join(format!(".tmp-{}", uuid::Uuid::new_v4().simple()));
        let mut opts = std::fs::OpenOptions::new();
        opts.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            opts.mode(0o600);
        }
        let write_res = (|| -> Result<()> {
            let mut f = opts.open(&tmp)?;
            f.write_all(data)?;
            f.flush()?;
            Ok(())
        })();
        if let Err(e) = write_res {
            let _ = std::fs::remove_file(&tmp);
            return Err(e);
        }
        if let Err(e) = std::fs::rename(&tmp, &dest) {
            let _ = std::fs::remove_file(&tmp);
            return Err(e.into());
        }
        Ok((digest, hex, len))
    }

    /// Reads and verifies a blob by exact length and SHA-256 digest.
    /// Deletes any corrupted file on mismatch so the next IMAP fetch writes a clean copy.
    fn get_verified(&self, expected_digest: &[u8; 32], expected_len: u64) -> Option<Vec<u8>> {
        if expected_len > MAX_BLOB_FILE_BYTES {
            return None;
        }
        let hex = hex_encode(expected_digest);
        let path = self.path_for(&hex)?;
        let meta = std::fs::metadata(&path).ok()?;
        if !meta.is_file() {
            return None;
        }
        if meta.len() != expected_len {
            let _ = std::fs::remove_file(&path);
            return None;
        }
        let bytes = std::fs::read(&path).ok()?;
        if bytes.len() as u64 != expected_len || &sha256_bytes(&bytes) != expected_digest {
            let _ = std::fs::remove_file(&path);
            return None;
        }
        Some(bytes)
    }

    /// Fast metadata check used to verify referenced blobs are still present on disk.
    pub(super) fn exists_valid(&self, sha256_hex: &str, expected_len: u64) -> bool {
        if expected_len > MAX_BLOB_FILE_BYTES {
            return false;
        }
        let Some(path) = self.path_for(sha256_hex) else {
            return false;
        };
        std::fs::metadata(&path).is_ok_and(|m| m.is_file() && m.len() == expected_len)
    }

    /// Removes an unreferenced blob file from disk and cleans up its bucket if empty.
    pub(super) fn remove(&self, sha256_hex: &str) {
        let Some(path) = self.path_for(sha256_hex) else {
            return;
        };
        let _ = std::fs::remove_file(&path);
        if let Some(parent) = path.parent() {
            let _ = std::fs::remove_dir(parent);
        }
    }

    /// Encodes a raw RFC 822 email, extracting any leaf MIME part >= `BLOB_PART_MIN_BYTES`
    /// into the content-addressed blob directory and compressing the remaining skeleton.
    pub(super) fn encode_raw(&self, raw: &[u8]) -> Result<EncodedBody> {
        if raw.len() < BLOB_PART_MIN_BYTES {
            return Ok(EncodedBody { stored: compress_raw(raw), blobs: Vec::new() });
        }
        let Some(parsed) = MessageParser::default().parse(raw) else {
            return Ok(EncodedBody { stored: compress_raw(raw), blobs: Vec::new() });
        };

        let mut spans: Vec<(usize, usize, Encoding)> = parsed
            .parts
            .iter()
            .filter(|p| !matches!(p.body, PartType::Multipart(_) | PartType::Message(_)))
            .filter(|p| {
                p.offset_body < p.offset_end
                    && p.offset_end <= raw.len()
                    && (p.offset_end - p.offset_body) >= BLOB_PART_MIN_BYTES
            })
            .map(|p| (p.offset_body, p.offset_end, p.encoding))
            .collect();

        if spans.is_empty() {
            return Ok(EncodedBody { stored: compress_raw(raw), blobs: Vec::new() });
        }

        spans.sort_unstable_by_key(|&(start, end, _)| (start, end));
        let mut disjoint = Vec::with_capacity(spans.len());
        let mut cursor = 0usize;
        for (start, end, enc) in spans {
            if start >= cursor {
                disjoint.push((start, end, enc));
                cursor = end;
            }
        }
        if disjoint.is_empty() {
            return Ok(EncodedBody { stored: compress_raw(raw), blobs: Vec::new() });
        }

        let mut refs = Vec::with_capacity(disjoint.len());
        let mut blobs = Vec::with_capacity(disjoint.len());
        let mut seen = HashSet::with_capacity(disjoint.len());
        let mut prev_end = 0usize;

        for (start, end, encoding) in disjoint {
            let prefix = raw[prev_end..start].to_vec();
            let slice = &raw[start..end];
            let (kind, digest, hex, raw_len, line_len, flags) = if encoding == Encoding::Base64 {
                if let Some((decoded, line_len, crlf, trailing_nl)) = detect_base64_layout(slice) {
                    let (digest, hex, len) = self.put(&decoded)?;
                    let flags = (if crlf { FLAG_CRLF } else { 0 }) | (if trailing_nl { FLAG_TRAILING_NL } else { 0 });
                    (KIND_BASE64, digest, hex, len, line_len, flags)
                } else {
                    let (digest, hex, len) = self.put(slice)?;
                    (KIND_RAW, digest, hex, len, 0, 0)
                }
            } else {
                let (digest, hex, len) = self.put(slice)?;
                (KIND_RAW, digest, hex, len, 0, 0)
            };
            if seen.insert(hex.clone()) {
                blobs.push((hex, raw_len));
            }
            refs.push(PartRef { kind, sha256: digest, raw_len, line_len, flags, prefix });
            prev_end = end;
        }
        let tail = &raw[prev_end..];

        let manifest = serialize_manifest(&refs, tail)?;
        let mut enc = ZlibEncoder::new(Vec::with_capacity(manifest.len() / 2 + 16), Compression::fast());
        enc.write_all(&manifest)?;
        let compressed = enc.finish()?;

        let mut stored = Vec::with_capacity(BLOB_MAGIC.len() + compressed.len());
        stored.extend_from_slice(BLOB_MAGIC);
        stored.extend_from_slice(&compressed);

        Ok(EncodedBody { stored, blobs })
    }

    /// Reconstructs a stored body (legacy raw, `ZLIB_MAGIC`, or `BLOB_MAGIC`) back into exact RFC 822 bytes.
    /// Returns `None` if any referenced content-addressed blob is missing or fails SHA-256 verification.
    pub(super) fn decode_raw(&self, stored: &[u8]) -> Option<Vec<u8>> {
        let Some(payload) = stored.strip_prefix(BLOB_MAGIC) else {
            return Some(decompress_raw(stored));
        };
        let (refs, tail) = parse_manifest(payload)?;
        let estimated_extra: usize = refs
            .iter()
            .map(|r| {
                let rendered = if r.kind == KIND_BASE64 {
                    (r.raw_len as usize).saturating_mul(4) / 3 + 64
                } else {
                    r.raw_len as usize
                };
                r.prefix.len().saturating_add(rendered)
            })
            .sum();
        let mut out = Vec::with_capacity(estimated_extra.saturating_add(tail.len()));
        for r in refs {
            out.extend_from_slice(&r.prefix);
            let blob = self.get_verified(&r.sha256, r.raw_len)?;
            match r.kind {
                KIND_RAW => out.extend_from_slice(&blob),
                KIND_BASE64 => {
                    let crlf = (r.flags & FLAG_CRLF) != 0;
                    let trailing_nl = (r.flags & FLAG_TRAILING_NL) != 0;
                    out.extend_from_slice(&encode_base64_layout(&blob, r.line_len, crlf, trailing_nl));
                }
                _ => return None,
            }
        }
        out.extend_from_slice(&tail);
        Some(out)
    }

    /// Returns unique `(sha256_hex, size)` references embedded in a stored `BLOB_MAGIC` payload.
    pub(super) fn extract_refs(stored: &[u8]) -> Vec<(String, u64)> {
        let Some(payload) = stored.strip_prefix(BLOB_MAGIC) else {
            return Vec::new();
        };
        let Some((refs, _)) = parse_manifest(payload) else {
            return Vec::new();
        };
        let mut seen = HashSet::with_capacity(refs.len());
        let mut out = Vec::with_capacity(refs.len());
        for r in refs {
            let hex = hex_encode(&r.sha256);
            if seen.insert(hex.clone()) {
                out.push((hex, r.raw_len));
            }
        }
        out
    }

    /// True if `stored` is valid and all referenced disk blobs (if any) exist with matching lengths.
    pub(super) fn all_blobs_present(&self, stored: &[u8]) -> bool {
        let Some(payload) = stored.strip_prefix(BLOB_MAGIC) else {
            return true;
        };
        let Some((refs, _)) = parse_manifest(payload) else {
            return false;
        };
        refs.iter().all(|r| self.exists_valid(&hex_encode(&r.sha256), r.raw_len))
    }
}

fn serialize_manifest(refs: &[PartRef], tail: &[u8]) -> Result<Vec<u8>> {
    let cap: usize = 8 + tail.len() + refs.iter().map(|r| 48 + r.prefix.len()).sum::<usize>();
    let mut buf = Vec::with_capacity(cap);
    let count = u32::try_from(refs.len()).map_err(|_| anyhow!("Too many MIME parts"))?;
    buf.extend_from_slice(&count.to_le_bytes());
    for r in refs {
        buf.push(r.kind);
        buf.extend_from_slice(&r.sha256);
        buf.extend_from_slice(&r.raw_len.to_le_bytes());
        buf.extend_from_slice(&r.line_len.to_le_bytes());
        buf.push(r.flags);
        let plen = u32::try_from(r.prefix.len()).map_err(|_| anyhow!("Skeleton segment too large"))?;
        buf.extend_from_slice(&plen.to_le_bytes());
        buf.extend_from_slice(&r.prefix);
    }
    let tlen = u32::try_from(tail.len()).map_err(|_| anyhow!("Skeleton tail too large"))?;
    buf.extend_from_slice(&tlen.to_le_bytes());
    buf.extend_from_slice(tail);
    Ok(buf)
}

fn read_exact<'a>(cur: &mut &'a [u8], n: usize) -> Option<&'a [u8]> {
    if cur.len() < n {
        return None;
    }
    let (head, rest) = cur.split_at(n);
    *cur = rest;
    Some(head)
}

fn read_u32(cur: &mut &[u8]) -> Option<u32> {
    let b: [u8; 4] = read_exact(cur, 4)?.try_into().ok()?;
    Some(u32::from_le_bytes(b))
}

fn read_u64(cur: &mut &[u8]) -> Option<u64> {
    let b: [u8; 8] = read_exact(cur, 8)?.try_into().ok()?;
    Some(u64::from_le_bytes(b))
}

fn read_u16(cur: &mut &[u8]) -> Option<u16> {
    let b: [u8; 2] = read_exact(cur, 2)?.try_into().ok()?;
    Some(u16::from_le_bytes(b))
}

fn parse_manifest(compressed: &[u8]) -> Option<(Vec<PartRef>, Vec<u8>)> {
    let mut dec = ZlibDecoder::new(compressed);
    let mut raw = Vec::with_capacity(compressed.len().saturating_mul(3));
    dec.read_to_end(&mut raw).ok()?;
    let mut cur = raw.as_slice();
    let count = read_u32(&mut cur)? as usize;
    if count > 4096 {
        return None;
    }
    let mut refs = Vec::with_capacity(count);
    for _ in 0..count {
        let kind = *read_exact(&mut cur, 1)?.first()?;
        let sha256: [u8; 32] = read_exact(&mut cur, 32)?.try_into().ok()?;
        let raw_len = read_u64(&mut cur)?;
        let line_len = read_u16(&mut cur)?;
        let flags = *read_exact(&mut cur, 1)?.first()?;
        let plen = read_u32(&mut cur)? as usize;
        let prefix = read_exact(&mut cur, plen)?.to_vec();
        refs.push(PartRef { kind, sha256, raw_len, line_len, flags, prefix });
    }
    let tlen = read_u32(&mut cur)? as usize;
    let tail = read_exact(&mut cur, tlen)?.to_vec();
    if !cur.is_empty() {
        return None;
    }
    Some((refs, tail))
}
