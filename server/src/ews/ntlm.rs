//! NTLMv2 for HTTP (MS-NLMP), enough for on-premises Exchange Web Services.
//!
//! Only authentication is negotiated: no signing, sealing or key exchange, so no session key
//! is sent. Raw NTLMSSP tokens are also accepted by IIS under the `Negotiate` scheme.

use base64::{Engine, engine::general_purpose::STANDARD};
use hmac::{Hmac, KeyInit, Mac};
use md4::{Digest, Md4};
use md5::Md5;
use rand::Rng;

const SIGNATURE: &[u8; 8] = b"NTLMSSP\0";

const NEGOTIATE_UNICODE: u32 = 0x0000_0001;
const NEGOTIATE_OEM: u32 = 0x0000_0002;
const REQUEST_TARGET: u32 = 0x0000_0004;
const NEGOTIATE_NTLM: u32 = 0x0000_0200;
const ALWAYS_SIGN: u32 = 0x0000_8000;
const EXTENDED_SESSIONSECURITY: u32 = 0x0008_0000;
const NEGOTIATE_TARGET_INFO: u32 = 0x0080_0000;
const NEGOTIATE_128: u32 = 0x2000_0000;
const KEY_EXCH: u32 = 0x4000_0000;
const NEGOTIATE_56: u32 = 0x8000_0000;

const CLIENT_FLAGS: u32 = NEGOTIATE_UNICODE
    | NEGOTIATE_OEM
    | REQUEST_TARGET
    | NEGOTIATE_NTLM
    | ALWAYS_SIGN
    | EXTENDED_SESSIONSECURITY
    | NEGOTIATE_TARGET_INFO
    | NEGOTIATE_128
    | NEGOTIATE_56;

/// `DOMAIN\user` → ("DOMAIN", "user"); `user@corp.example` and plain names keep an empty domain
/// (Windows resolves UPNs itself).
pub fn split_user(login: &str) -> (String, String) {
    match login.split_once('\\') {
        Some((d, u)) => (d.to_string(), u.to_string()),
        None => (String::new(), login.to_string()),
    }
}

fn utf16le(s: &str) -> Vec<u8> {
    s.encode_utf16().flat_map(|c| c.to_le_bytes()).collect()
}

fn hmac_md5(key: &[u8], parts: &[&[u8]]) -> [u8; 16] {
    let mut mac = <Hmac<Md5> as KeyInit>::new_from_slice(key).expect("hmac accepts any key length");
    for p in parts {
        mac.update(p);
    }
    mac.finalize().into_bytes().into()
}

/// NTOWFv2: HMAC-MD5(MD4(UTF-16LE(password)), UTF-16LE(UPPER(user) + domain)).
pub fn ntowf_v2(password: &str, user: &str, domain: &str) -> [u8; 16] {
    let nt_hash: [u8; 16] = Md4::digest(utf16le(password)).into();
    hmac_md5(&nt_hash, &[&utf16le(&(user.to_uppercase() + domain))])
}

/// Type 1 (NEGOTIATE) message, base64.
pub fn negotiate() -> String {
    let mut m = Vec::with_capacity(32);
    m.extend_from_slice(SIGNATURE);
    m.extend_from_slice(&1u32.to_le_bytes());
    m.extend_from_slice(&CLIENT_FLAGS.to_le_bytes());
    // empty domain + workstation security buffers
    m.extend_from_slice(&[0u8; 16]);
    STANDARD.encode(m)
}

#[derive(Debug)]
pub struct Challenge {
    pub flags: u32,
    pub server_challenge: [u8; 8],
    pub target_info: Vec<u8>,
}

fn u16_at(b: &[u8], i: usize) -> Option<u16> {
    Some(u16::from_le_bytes(b.get(i..i + 2)?.try_into().ok()?))
}
fn u32_at(b: &[u8], i: usize) -> Option<u32> {
    Some(u32::from_le_bytes(b.get(i..i + 4)?.try_into().ok()?))
}

/// Parses a base64 type 2 (CHALLENGE) message.
pub fn parse_challenge(b64: &str) -> Option<Challenge> {
    let b = STANDARD.decode(b64.trim()).ok()?;
    if b.get(..8)? != SIGNATURE || u32_at(&b, 8)? != 2 {
        return None;
    }
    let flags = u32_at(&b, 20)?;
    let server_challenge: [u8; 8] = b.get(24..32)?.try_into().ok()?;
    let target_info = if b.len() >= 48 {
        let len = u16_at(&b, 40)? as usize;
        let off = u32_at(&b, 44)? as usize;
        b.get(off..off + len).map(<[u8]>::to_vec).unwrap_or_default()
    } else {
        vec![]
    };
    Some(Challenge { flags, server_challenge, target_info })
}

/// MsvAvTimestamp (AvId 7) from the challenge's target info.
fn av_timestamp(target_info: &[u8]) -> Option<[u8; 8]> {
    let mut i = 0;
    while i + 4 <= target_info.len() {
        let id = u16_at(target_info, i)?;
        let len = u16_at(target_info, i + 2)? as usize;
        if id == 0 {
            break;
        }
        if id == 7 && len == 8 {
            return target_info.get(i + 4..i + 12)?.try_into().ok();
        }
        i += 4 + len;
    }
    None
}

fn filetime_now() -> [u8; 8] {
    // 100ns ticks since 1601-01-01
    let unix = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default();
    let ticks = (unix.as_secs() + 11_644_473_600) * 10_000_000 + u64::from(unix.subsec_nanos() / 100);
    ticks.to_le_bytes()
}

/// (LmChallengeResponse, NtChallengeResponse) for NTLMv2.
pub fn responses(
    ntowf: &[u8; 16],
    server_challenge: &[u8; 8],
    client_challenge: &[u8; 8],
    timestamp: &[u8; 8],
    target_info: &[u8],
) -> (Vec<u8>, Vec<u8>) {
    let mut temp = Vec::with_capacity(32 + target_info.len());
    temp.extend_from_slice(&[1, 1, 0, 0, 0, 0, 0, 0]);
    temp.extend_from_slice(timestamp);
    temp.extend_from_slice(client_challenge);
    temp.extend_from_slice(&[0; 4]);
    temp.extend_from_slice(target_info);
    temp.extend_from_slice(&[0; 4]);
    let proof = hmac_md5(ntowf, &[server_challenge, &temp]);
    let mut nt = proof.to_vec();
    nt.extend_from_slice(&temp);
    let mut lm = hmac_md5(ntowf, &[server_challenge, client_challenge]).to_vec();
    lm.extend_from_slice(client_challenge);
    (lm, nt)
}

/// Type 3 (AUTHENTICATE) message, base64.
pub fn authenticate(ch: &Challenge, login: &str, password: &str) -> String {
    let (domain, user) = split_user(login);
    let ntowf = ntowf_v2(password, &user, &domain);
    let mut cc = [0u8; 8];
    rand::rng().fill_bytes(&mut cc);
    let server_ts = av_timestamp(&ch.target_info);
    let ts = server_ts.unwrap_or_else(filetime_now);
    let (mut lm, nt) = responses(&ntowf, &ch.server_challenge, &cc, &ts, &ch.target_info);
    if server_ts.is_some() {
        // MS-NLMP 3.1.5.1.2: with MsvAvTimestamp the LM response is Z(24).
        lm = vec![0; 24];
    }
    let domain = utf16le(&domain);
    let user = utf16le(&user);
    let workstation = utf16le("PELTYMAIL");
    let flags = (ch.flags & !KEY_EXCH) | NEGOTIATE_UNICODE;

    const HEADER: usize = 64;
    let mut payload = Vec::new();
    let mut header = Vec::with_capacity(HEADER);
    header.extend_from_slice(SIGNATURE);
    header.extend_from_slice(&3u32.to_le_bytes());
    let mut field = |data: &[u8], header: &mut Vec<u8>| {
        let off = (HEADER + payload.len()) as u32;
        let len = data.len() as u16;
        header.extend_from_slice(&len.to_le_bytes());
        header.extend_from_slice(&len.to_le_bytes());
        header.extend_from_slice(&off.to_le_bytes());
        payload.extend_from_slice(data);
    };
    field(&lm, &mut header);
    field(&nt, &mut header);
    field(&domain, &mut header);
    field(&user, &mut header);
    field(&workstation, &mut header);
    field(&[], &mut header); // encrypted random session key
    header.extend_from_slice(&flags.to_le_bytes());
    debug_assert_eq!(header.len(), HEADER);
    header.extend_from_slice(&payload);
    STANDARD.encode(header)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hex(b: &[u8]) -> String {
        b.iter().map(|x| format!("{x:02x}")).collect()
    }

    // MS-NLMP 4.2.4 "NTLMv2 Authentication" test vectors.
    #[test]
    fn ms_nlmp_ntlmv2_vectors() {
        let ntowf = ntowf_v2("Password", "User", "Domain");
        assert_eq!(hex(&ntowf), "0c868a403bfd7a93a3001ef22ef02e3f");
        let server = [0x01, 0x23, 0x45, 0x67, 0x89, 0xab, 0xcd, 0xef];
        let client = [0xaa; 8];
        let ts = [0u8; 8];
        let mut ti = vec![0x02, 0x00, 0x0c, 0x00];
        ti.extend(utf16le("Domain"));
        ti.extend([0x01, 0x00, 0x0c, 0x00]);
        ti.extend(utf16le("Server"));
        ti.extend([0, 0, 0, 0]);
        let (lm, nt) = responses(&ntowf, &server, &client, &ts, &ti);
        assert_eq!(hex(&nt[..16]), "68cd0ab851e51c96aabc927bebef6a1c");
        assert_eq!(hex(&lm), "86c35097ac9cec102554764a57cccc19aaaaaaaaaaaaaaaa");
    }

    #[test]
    fn challenge_roundtrip() {
        // signature, type 2, empty target name, flags, challenge, reserved, target info
        let mut ti = vec![0x07, 0x00, 0x08, 0x00, 1, 2, 3, 4, 5, 6, 7, 8, 0, 0, 0, 0];
        let mut m = SIGNATURE.to_vec();
        m.extend(2u32.to_le_bytes());
        m.extend([0, 0, 0, 0, 48, 0, 0, 0]);
        m.extend(CLIENT_FLAGS.to_le_bytes());
        m.extend([9u8; 8]);
        m.extend([0u8; 8]);
        m.extend((ti.len() as u16).to_le_bytes());
        m.extend((ti.len() as u16).to_le_bytes());
        m.extend(48u32.to_le_bytes());
        m.append(&mut ti);
        let ch = parse_challenge(&STANDARD.encode(&m)).unwrap();
        assert_eq!(ch.server_challenge, [9u8; 8]);
        assert_eq!(av_timestamp(&ch.target_info), Some([1, 2, 3, 4, 5, 6, 7, 8]));
        let t3 = STANDARD.decode(authenticate(&ch, "CORP\\alice", "pw")).unwrap();
        assert_eq!(&t3[..8], SIGNATURE);
        assert_eq!(u32_at(&t3, 8), Some(3));
        // LM response is zeroed when the server sent a timestamp
        let lm_off = u32_at(&t3, 16).unwrap() as usize;
        assert_eq!(&t3[lm_off..lm_off + 24], &[0u8; 24]);
        assert_eq!(split_user("alice@corp.example"), (String::new(), "alice@corp.example".into()));
    }
}
