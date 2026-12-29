//! Exchange web-distributed OAB: MS-OXWOAB §2.2 and MS-OXOAB §§2.9, 2.11.
//! Full snapshots only, decompressed in-process with the pure-Rust `lzxd` crate.
//! The caller supplies a trusted, explicitly configured OAB directory or oab.xml URL;
//! it need not have the same origin as the SOAP endpoint. Never pass a request-supplied URL.
use super::{Creds, http_client, ntlm, ntlm_challenge, ntlm_offer, transport_err};
use crate::error::{AppError, AppResult};
use quick_xml::{Reader, events::Event};
use reqwest::{Client, Response, StatusCode, header::AUTHORIZATION};
use sha1::{Digest, Sha1};
use std::collections::HashSet;
use url::Url;

const MIB: usize = 1024 * 1024;
const WIRE: usize = 32 * MIB;
const PLAIN: usize = 64 * MIB;
const RECORDS: usize = 250_000;
static SLOTS: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(2);

fn bad(msg: &str) -> AppError {
    AppError::upstream(format!("Exchange OAB: {msg}"))
}
fn malformed() -> AppError {
    bad("malformed or truncated v4 file")
}

fn manifest_url(input: &str) -> AppResult<Url> {
    let mut u = Url::parse(input).map_err(|_| bad("invalid manifest URL"))?;
    if u.scheme() != "https"
        || u.host().is_none()
        || !u.username().is_empty()
        || u.password().is_some()
        || u.query().is_some()
        || u.fragment().is_some()
    {
        return Err(bad(
            "expected an HTTPS directory or oab.xml without credentials, query, or fragment",
        ));
    }
    if !u
        .path_segments()
        .and_then(|mut s| s.next_back())
        .is_some_and(|s| s.eq_ignore_ascii_case("oab.xml"))
    {
        u.path_segments_mut()
            .map_err(|_| bad("invalid directory"))?
            .pop_if_empty()
            .push("oab.xml");
    }
    Ok(u)
}

async fn limited(mut r: Response, max: usize) -> AppResult<Vec<u8>> {
    if r.content_length().is_some_and(|n| n > max as u64) {
        return Err(bad("response too large"));
    }
    let mut out = Vec::new();
    while let Some(chunk) = r
        .chunk()
        .await
        .map_err(|_| bad("incomplete HTTP response"))?
    {
        if chunk.len() > max - out.len() {
            return Err(bad("response too large"));
        }
        out.extend_from_slice(&chunk);
    }
    Ok(out)
}

// post_xml consumes a text response. Use GET and its shared client/challenge helpers instead.
async fn get(client: &Client, c: &Creds, u: &Url, max: usize) -> AppResult<Vec<u8>> {
    let send = |token: String| client.get(u.clone()).header(AUTHORIZATION, token).send();
    let err = |e| transport_err(u.as_str(), e);
    let mut r = client
        .get(u.clone())
        .basic_auth(&c.login, Some(&c.password))
        .send()
        .await
        .map_err(err)?;
    if r.status() == StatusCode::UNAUTHORIZED
        && let Some(neg) = ntlm_offer(&r)
    {
        let scheme = if neg { "Negotiate" } else { "NTLM" };
        limited(r, 64 * 1024).await?;
        r = send(format!("{scheme} {}", ntlm::negotiate()))
            .await
            .map_err(err)?;
        if r.status() == StatusCode::UNAUTHORIZED {
            let challenge = ntlm_challenge(&r).ok_or_else(|| bad("missing NTLM challenge"))?;
            limited(r, 64 * 1024).await?;
            r = send(format!(
                "{scheme} {}",
                ntlm::authenticate(&challenge, &c.login, &c.password)
            ))
            .await
            .map_err(err)?;
        }
    }
    if r.status() != StatusCode::OK {
        return Err(bad(&format!("GET returned HTTP {}", r.status())));
    }
    limited(r, max).await
}

struct Full {
    url: Url,
    size: usize,
    plain: usize,
    sha: [u8; 20],
}

fn manifest(base: &Url, xml: &[u8]) -> AppResult<Vec<Full>> {
    let xml = std::str::from_utf8(xml).map_err(|_| bad("manifest is not UTF-8"))?;
    // Bound the tree before using the shared DOM parser (including recursive drop).
    let mut reader = Reader::from_str(xml);
    let mut depth = 0usize;
    let mut nodes = 0;
    loop {
        match reader
            .read_event()
            .map_err(|_| bad("invalid manifest XML"))?
        {
            Event::Start(_) => {
                depth += 1;
                nodes += 1;
            }
            Event::Empty(_) => nodes += 1,
            Event::End(_) => depth = depth.checked_sub(1).ok_or_else(malformed)?,
            Event::DocType(_) => return Err(bad("DTD not allowed in manifest")),
            Event::Eof => break,
            _ => (),
        }
        if depth > 8 || nodes > 8192 {
            return Err(bad("manifest too complex"));
        }
    }
    let dom = super::parse_xml(xml).ok_or_else(|| bad("invalid manifest"))?;
    let root = dom
        .child("OAB")
        .filter(|_| dom.children.len() == 1)
        .ok_or_else(|| bad("expected OAB manifest"))?;
    let mut files = Vec::new();
    let (mut wire_left, mut plain_left) = (WIRE, PLAIN);
    for list in root.children_named("OAL") {
        let mut entries = list.children_named("Full");
        let f = entries.next().ok_or_else(|| bad("missing Full snapshot"))?;
        if entries.next().is_some() || f.attr("ver") != Some("32") || !f.children.is_empty() {
            return Err(bad("expected one v4 Full per OAL"));
        }
        let filename = f.text.trim();
        if filename.is_empty()
            || filename.len() > 255
            || filename.starts_with('.')
            || !filename
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || b"._-".contains(&c))
        {
            return Err(bad("unsafe Full filename"));
        }
        let size_attr = |key| {
            f.attr(key)
                .and_then(|s| s.parse::<usize>().ok())
                .filter(|n| *n > 0)
                .ok_or_else(|| bad("missing or invalid Full size"))
        };
        let size = size_attr("size")?;
        let plain = size_attr("uncompressedsize")?;
        wire_left = wire_left
            .checked_sub(size)
            .ok_or_else(|| bad("compressed snapshot budget exceeded"))?;
        plain_left = plain_left
            .checked_sub(plain)
            .ok_or_else(|| bad("expanded snapshot budget exceeded"))?;
        let mut sha = [0; 20];
        hex::decode_to_slice(f.attr("SHA").unwrap_or(""), &mut sha)
            .map_err(|_| bad("invalid Full checksum"))?;
        if files.len() == 32 {
            return Err(bad("too many address lists"));
        }
        files.push(Full {
            url: base
                .join(filename)
                .map_err(|_| bad("invalid Full filename"))?,
            size,
            plain,
            sha,
        });
    }
    if files.is_empty() {
        return Err(bad("no address lists in manifest"));
    }
    Ok(files)
}

fn take<'a>(s: &mut &'a [u8], n: usize) -> AppResult<&'a [u8]> {
    s.split_off(..n).ok_or_else(malformed)
}
fn word(s: &mut &[u8]) -> AppResult<u32> {
    Ok(u32::from_le_bytes(take(s, 4)?.try_into().unwrap()))
}
fn frame<'a>(s: &mut &'a [u8]) -> AppResult<&'a [u8]> {
    let n = word(s)?.checked_sub(4).ok_or_else(malformed)?;
    take(s, n as usize)
}

/// OAB full compression container (MS-OXOAB 2.11.2): a header, then blocks that are
/// either stored or a self-contained LZX stream. libmspack resets the decoder per block,
/// so each block is one fresh LZX chunk. The manifest SHA-1 already covers the wire bytes.
fn expand(data: &[u8], expected: usize) -> AppResult<Vec<u8>> {
    let mut s = data;
    if word(&mut s)? != 3 || word(&mut s)? != 1 {
        return Err(bad("not an OAB full compression container (3.1)"));
    }
    let max = word(&mut s)? as usize;
    let mut left = word(&mut s)? as usize;
    if left != expected || left == 0 || left > PLAIN {
        return Err(bad("wrong expansion size"));
    }
    if max == 0 || max > lzxd::MAX_CHUNK_SIZE {
        return Err(bad("unsupported block size (over 32 KB)"));
    }
    // Same window choice as libmspack's oabd.c.
    let mut bits = 17;
    while bits < 25 && (1usize << bits) < max {
        bits += 1;
    }
    let window = match bits {
        17 => lzxd::WindowSize::KB128,
        18 => lzxd::WindowSize::KB256,
        19 => lzxd::WindowSize::KB512,
        20 => lzxd::WindowSize::MB1,
        21 => lzxd::WindowSize::MB2,
        22 => lzxd::WindowSize::MB4,
        23 => lzxd::WindowSize::MB8,
        24 => lzxd::WindowSize::MB16,
        _ => lzxd::WindowSize::MB32,
    };
    let mut out = Vec::with_capacity(expected);
    let mut blocks = 0;
    while left != 0 {
        let flag = word(&mut s)?;
        let wire = word(&mut s)? as usize;
        let plain = word(&mut s)? as usize;
        word(&mut s)?; // CRC; integrity is already proven by the manifest SHA-1.
        blocks += 1;
        if blocks > 8192
            || flag > 1
            || wire == 0
            || plain == 0
            || plain > max
            || plain > left
            || (flag == 0 && wire != plain)
        {
            return Err(malformed());
        }
        let block = take(&mut s, wire)?;
        if flag == 0 {
            out.extend_from_slice(block);
        } else {
            let mut lzx = lzxd::Lzxd::new(window);
            let chunk = lzx
                .decompress_next(block, plain)
                .map_err(|_| bad("LZX decompression failed"))?;
            if chunk.len() != plain {
                return Err(malformed());
            }
            out.extend_from_slice(chunk);
        }
        left -= plain;
    }
    if !s.is_empty() || out.len() != expected {
        return Err(malformed());
    }
    Ok(out)
}

fn packed(s: &mut &[u8]) -> AppResult<usize> {
    let b = take(s, 1)?[0];
    if b < 128 {
        return Ok(b as usize);
    }
    if !(0x81..=0x84).contains(&b) {
        return Err(malformed());
    }
    let n = (b - 128) as usize;
    let v = take(s, n)?;
    if v[n - 1] == 0 || (n == 1 && v[0] < 128) {
        return Err(malformed());
    }
    let mut le = [0; 4];
    le[..n].copy_from_slice(v);
    Ok(u32::from_le_bytes(le) as usize)
}

fn table(s: &mut &[u8]) -> AppResult<Vec<u32>> {
    let count = word(s)? as usize;
    if count > 2048 {
        return Err(bad("too many record properties"));
    }
    (0..count)
        .map(|_| {
            let tag = word(s)?;
            word(s)?;
            Ok(tag)
        })
        .collect()
}

fn record<'a>(mut s: &'a [u8], tags: &[u32]) -> AppResult<Option<(&'a str, &'a str)>> {
    let bits = take(&mut s, tags.len().div_ceil(8))?;
    let (mut name, mut email) = (None, None);
    for (group, &mask) in bits.iter().enumerate() {
        if mask == 0 {
            continue;
        }
        for bit in 0..8 {
            if mask & (0x80 >> bit) == 0 {
                continue;
            }
            let tag = *tags.get(group * 8 + bit).ok_or_else(malformed)?;
            let ty = tag as u16;
            let count = match ty {
                0x1003 | 0x101e | 0x101f | 0x1102 => packed(&mut s)?,
                _ => 1,
            };
            if count > 65536 {
                return Err(bad("too many values in property"));
            }
            for _ in 0..count {
                match ty & !0x1000 {
                    3 => {
                        packed(&mut s)?;
                    }
                    11 => {
                        take(&mut s, 1)?;
                    }
                    13 => (), // Object presence alone is encoded.
                    0x102 => {
                        let n = packed(&mut s)?;
                        take(&mut s, n)?;
                    }
                    0x1e | 0x1f => {
                        let n = s.iter().position(|b| *b == 0).ok_or_else(malformed)?;
                        let v = &take(&mut s, n + 1)?[..n];
                        if matches!(tag, 0x3001001f | 0x39fe001f) {
                            let v = std::str::from_utf8(v).map_err(|_| malformed())?.trim();
                            if v.len() > 4096 {
                                return Err(bad("address field too large"));
                            }
                            if tag == 0x3001001f {
                                name = Some(v);
                            } else {
                                email = Some(v);
                            }
                        }
                    }
                    _ => return Err(bad("unsupported property encoding")),
                }
            }
        }
    }
    if !s.is_empty() {
        return Err(malformed());
    }
    Ok(email
        .filter(|s| {
            s.split_once('@')
                .is_some_and(|(l, r)| !l.is_empty() && !r.is_empty() && !r.contains('@'))
                && !s.chars().any(|c| c.is_control() || c.is_whitespace())
        })
        .map(|e| (name.filter(|s| !s.is_empty()).unwrap_or(e), e)))
}

fn decode(mut s: &[u8], remaining: &mut usize) -> AppResult<Vec<(String, String)>> {
    if word(&mut s)? != 32 {
        return Err(bad("not v4 Full Details"));
    }
    word(&mut s)?; // File serial; integrity checked against the manifest before extraction.
    let count = word(&mut s)? as usize;
    *remaining = remaining
        .checked_sub(count)
        .ok_or_else(|| bad("too many address records"))?;
    let mut meta = frame(&mut s)?;
    let header = table(&mut meta)?;
    let detail = table(&mut meta)?;
    if !meta.is_empty() {
        return Err(malformed());
    }
    record(frame(&mut s)?, &header)?;
    let mut out = Vec::new();
    for _ in 0..count {
        if let Some((n, e)) = record(frame(&mut s)?, &detail)? {
            out.push((n.to_owned(), e.to_owned()));
        }
    }
    if !s.is_empty() {
        return Err(malformed());
    }
    Ok(out)
}

pub async fn download(c: &super::Creds, url: &str) -> AppResult<Vec<(String, String)>> {
    let _slot = SLOTS
        .try_acquire()
        .map_err(|_| bad("download busy; retry later"))?;
    let base = manifest_url(url)?;
    let client = http_client(c.accept_invalid_certs, false)?;
    let files = manifest(&base, &get(&client, c, &base, MIB).await?)?;
    let mut remaining = RECORDS;
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    for f in files {
        let bytes = get(&client, c, &f.url, f.size).await?;
        if bytes.len() != f.size || Sha1::digest(&bytes)[..] != f.sha {
            return Err(bad("Full size or checksum mismatch"));
        }
        let plain = f.plain;
        // Decompression and decoding are CPU-bound; a panic in either becomes an error here.
        let (entries, left) = tokio::task::spawn_blocking(move || {
            let data = expand(&bytes, plain)?;
            decode(&data, &mut remaining).map(|entries| (entries, remaining))
        })
        .await
        .map_err(|_| bad("decoder task failed"))??;
        remaining = left;
        out.extend(
            entries
                .into_iter()
                .filter(|(_, e)| seen.insert(e.to_ascii_lowercase())),
        );
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn le(v: u32) -> [u8; 4] {
        v.to_le_bytes()
    }

    fn framed(body: &[u8]) -> Vec<u8> {
        let mut f = le(body.len() as u32 + 4).to_vec();
        f.extend_from_slice(body);
        f
    }

    /// A v4 Full Details file with one named entry and one record without an address.
    fn v4_file() -> Vec<u8> {
        let mut meta = Vec::new();
        meta.extend(le(0)); // header table: no properties
        meta.extend(le(2)); // detail table: display name, SMTP address
        for tag in [0x3001001f_u32, 0x39fe001f] {
            meta.extend(le(tag));
            meta.extend(le(0));
        }
        let mut good = vec![0xC0];
        good.extend_from_slice(b"Ana Popescu\0ana@example.org\0");
        let mut nameless = vec![0x80];
        nameless.extend_from_slice(b"Meeting Room\0");
        let mut f = Vec::new();
        f.extend(le(32));
        f.extend(le(7));
        f.extend(le(2));
        f.extend(framed(&meta));
        f.extend(framed(&[]));
        f.extend(framed(&good));
        f.extend(framed(&nameless));
        f
    }

    fn container(plain: &[u8], max: u32, blocks: &[(u32, Vec<u8>, usize)]) -> Vec<u8> {
        let mut c = Vec::new();
        for v in [3, 1, max, plain.len() as u32] {
            c.extend(le(v));
        }
        for (flag, wire, plain_len) in blocks {
            for v in [*flag, wire.len() as u32, *plain_len as u32, 0] {
                c.extend(le(v));
            }
            c.extend_from_slice(wire);
        }
        c
    }

    #[test]
    fn stored_and_lzx_blocks_decode_to_entries() {
        let plain = v4_file();
        let (a, b) = plain.split_at(plain.len() / 2);
        let mut enc = lzxc::Encoder::new(lzxc::WindowSize::KB128);
        let compressed = enc.encode_chunk(b);
        let c = container(&plain, 0x8000, &[(0, a.to_vec(), a.len()), (1, compressed, b.len())]);
        let out = expand(&c, plain.len()).unwrap();
        assert_eq!(out, plain);
        let mut budget = RECORDS;
        let entries = decode(&out, &mut budget).unwrap();
        assert_eq!(entries, vec![("Ana Popescu".into(), "ana@example.org".into())]);
        assert_eq!(budget, RECORDS - 2);
    }

    #[test]
    fn rejects_oversized_blocks_and_bad_sizes() {
        let plain = v4_file();
        let ok = container(&plain, 0x8000, &[(0, plain.clone(), plain.len())]);
        assert!(expand(&ok, plain.len() + 1).is_err());
        let big = container(&plain, 0x10000, &[(0, plain.clone(), plain.len())]);
        assert!(expand(&big, plain.len()).is_err());
        let mut truncated = ok.clone();
        truncated.pop();
        assert!(expand(&truncated, plain.len()).is_err());
        let garbage = container(&plain, 0x8000, &[(1, vec![0xff; 40], plain.len())]);
        assert!(expand(&garbage, plain.len()).is_err());
    }

    #[test]
    fn manifest_urls_stay_in_the_configured_directory() {
        let base = manifest_url("https://mail.example/OAB/abc/").unwrap();
        assert_eq!(base.as_str(), "https://mail.example/OAB/abc/oab.xml");
        let sha = "00".repeat(20);
        let xml = format!(
            r#"<?xml version="1.0"?><OAB><OAL id="x" dn="/" name="GAL"><Full seq="1" ver="32" size="10" uncompressedsize="20" SHA="{sha}">a-1_b.lzx</Full></OAL></OAB>"#
        );
        let files = manifest(&base, xml.as_bytes()).unwrap();
        assert_eq!(files[0].url.as_str(), "https://mail.example/OAB/abc/a-1_b.lzx");
        for name in ["../x.lzx", "https://evil/x", ".hidden", "a/b.lzx"] {
            let bad = xml.replace("a-1_b.lzx", name);
            assert!(manifest(&base, bad.as_bytes()).is_err(), "{name}");
        }
        assert!(manifest_url("http://mail.example/OAB/").is_err());
        assert!(manifest_url("https://u:p@mail.example/OAB/").is_err());
    }
}
