//! S/MIME (RFC 8551): signing and encrypting whole messages with certificates.
//!
//! It happens here and not in the browser, so that attachments are covered and a decrypted
//! message goes through the same parser and HTML filter as any other. Private keys are sealed
//! in the database like the mail passwords.

use std::{
    sync::LazyLock,
    time::Duration,
};

use aes::cipher::{BlockModeDecrypt, BlockModeEncrypt, KeyIvInit, block_padding::Pkcs7};
use base64::{Engine, engine::general_purpose::STANDARD};
use chrono::{NaiveDate, Utc};
use mail_parser::MessageParser;
use rand::Rng;
use ring::signature::{EcdsaKeyPair, RsaKeyPair};
use rsa::pkcs8::{DecodePrivateKey, DecodePublicKey};
use rustls::pki_types::{
    CertificateDer, SignatureVerificationAlgorithm, TrustAnchor, UnixTime,
};
use serde::Serialize;
use sha2::Digest;

use crate::error::{AppError, AppResult};

const DATA: &[u8] = &[0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 1, 7, 1];
const SIGNED: &[u8] = &[0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 1, 7, 2];
const ENVELOPED: &[u8] = &[0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 1, 7, 3];
const AUTH_ENVELOPED: &[u8] = &[0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 1, 9, 16, 1, 23];
const CONTENT_TYPE: &[u8] = &[0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 1, 9, 3];
const MESSAGE_DIGEST: &[u8] = &[0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 1, 9, 4];
const SIGNING_TIME: &[u8] = &[0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 1, 9, 5];
const CAPABILITIES: &[u8] = &[0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 1, 9, 15];
const EMAIL_ADDRESS: &[u8] = &[0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 1, 9, 1];
const RSA: &[u8] = &[0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 1, 1, 1];
const RSA_OAEP: &[u8] = &[0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 1, 1, 7];
const RSA_PSS: &[u8] = &[0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 1, 1, 10];
const EC_KEY: &[u8] = &[0x2a, 0x86, 0x48, 0xce, 0x3d, 2, 1];
const ECDSA_SHA256: &[u8] = &[0x2a, 0x86, 0x48, 0xce, 0x3d, 4, 3, 2];
const ECDSA_SHA384: &[u8] = &[0x2a, 0x86, 0x48, 0xce, 0x3d, 4, 3, 3];
const P384: &[u8] = &[0x2b, 0x81, 4, 0, 34];
const SHA1: &[u8] = &[0x2b, 14, 3, 2, 26];
const SHA256: &[u8] = &[0x60, 0x86, 0x48, 1, 0x65, 3, 4, 2, 1];
const SHA384: &[u8] = &[0x60, 0x86, 0x48, 1, 0x65, 3, 4, 2, 2];
const SHA512: &[u8] = &[0x60, 0x86, 0x48, 1, 0x65, 3, 4, 2, 3];
const AES: &[u8] = &[0x60, 0x86, 0x48, 1, 0x65, 3, 4, 1];
const AES256_CBC: &[u8] = &[0x60, 0x86, 0x48, 1, 0x65, 3, 4, 1, 42];
const DES3_CBC: &[u8] = &[0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 3, 7];
const EXT_KEY_USAGE: &[u8] = &[0x55, 0x1d, 15];
const EXT_ALT_NAME: &[u8] = &[0x55, 0x1d, 17];
const EXT_KEY_ID: &[u8] = &[0x55, 0x1d, 14];
const EKU_EMAIL: &[u8] = &[0x2b, 6, 1, 5, 5, 7, 3, 4];

// ------------------------------------------------------------------ ASN.1

/// One ASN.1 value. Mail programs write CMS in BER with unknown lengths, unsorted sets and
/// split strings, so strict DER readers do not work here.
#[derive(Clone, Copy)]
struct Node<'a> {
    tag: u8,
    body: &'a [u8],
    raw: &'a [u8],
}

impl<'a> Node<'a> {
    fn read(input: &'a [u8], depth: u8) -> Option<(Node<'a>, &'a [u8])> {
        let (&tag, rest) = input.split_first()?;
        if tag & 0x1f == 0x1f || depth > 24 {
            return None;
        }
        let (&first, rest) = rest.split_first()?;
        if first == 0x80 {
            if tag & 0x20 == 0 {
                return None;
            }
            let mut left = rest;
            while !left.starts_with(&[0, 0]) {
                left = Node::read(left, depth + 1)?.1;
            }
            let body = &rest[..rest.len() - left.len()];
            let left = &left[2..];
            return Some((Node { tag, body, raw: &input[..input.len() - left.len()] }, left));
        }
        let (len, rest) = if first < 0x80 {
            (first as usize, rest)
        } else {
            let n = (first & 0x7f) as usize;
            if n > 4 || rest.len() < n {
                return None;
            }
            (rest[..n].iter().fold(0usize, |l, b| l << 8 | *b as usize), &rest[n..])
        };
        let (body, left) = rest.split_at_checked(len)?;
        Some((Node { tag, body, raw: &input[..input.len() - left.len()] }, left))
    }

    fn parse(input: &'a [u8]) -> Option<Node<'a>> {
        Node::read(input, 0).map(|n| n.0)
    }

    fn kids(&self) -> Vec<Node<'a>> {
        let mut out = vec![];
        let mut left = self.body;
        while !left.is_empty() {
            let Some((n, rest)) = Node::read(left, 0) else { return vec![] };
            out.push(n);
            left = rest;
        }
        out
    }

    /// The bytes of a string, also when it comes in pieces.
    fn bytes(&self) -> Vec<u8> {
        self.joined(0)
    }

    fn joined(&self, depth: u8) -> Vec<u8> {
        if self.tag & 0x20 == 0 || depth > 8 {
            return self.body.to_vec();
        }
        self.kids().iter().flat_map(|k| k.joined(depth + 1)).collect()
    }
}

fn tlv(tag: u8, body: &[u8]) -> Vec<u8> {
    let mut out = vec![tag];
    if body.len() < 0x80 {
        out.push(body.len() as u8);
    } else {
        let len = body.len().to_be_bytes();
        let len = &len[len.iter().take_while(|b| **b == 0).count()..];
        out.push(0x80 | len.len() as u8);
        out.extend(len);
    }
    out.extend(body);
    out
}

fn seq(parts: &[&[u8]]) -> Vec<u8> {
    tlv(0x30, &parts.concat())
}

fn set(mut parts: Vec<Vec<u8>>) -> Vec<u8> {
    parts.sort();
    tlv(0x31, &parts.concat())
}

fn oid(o: &[u8]) -> Vec<u8> {
    tlv(6, o)
}

fn algorithm(o: &[u8]) -> Vec<u8> {
    seq(&[&oid(o), &[5, 0]])
}

// ------------------------------------------------------------------ certificates

/// What we need from a certificate.
#[derive(Clone, Debug)]
pub struct Cert {
    pub der: Vec<u8>,
    serial: Vec<u8>,
    issuer: Vec<u8>,
    spki: Vec<u8>,
    key_id: Option<Vec<u8>>,
    pub emails: Vec<String>,
    pub name: String,
    pub issuer_name: String,
    pub not_before: i64,
    pub not_after: i64,
    /// Others can encrypt for it.
    pub can_encrypt: bool,
}

fn asn1_time(n: &Node) -> Option<i64> {
    let s = std::str::from_utf8(n.body).ok()?.strip_suffix('Z')?;
    let s = match n.tag {
        0x17 => format!("{}{s}", if s.get(..2)? < "50" { "20" } else { "19" }),
        0x18 => s.to_string(),
        _ => return None,
    };
    let num = |a: usize, b: usize| s.get(a..b)?.parse::<u32>().ok();
    let day = NaiveDate::from_ymd_opt(num(0, 4)? as i32, num(4, 6)?, num(6, 8)?)?;
    Some(day.and_hms_opt(num(8, 10)?, num(10, 12)?, num(12, 14)?)?.and_utc().timestamp())
}

fn asn1_text(n: &Node) -> String {
    if n.tag == 0x1e {
        let units: Vec<u16> = n.body.chunks_exact(2).map(|c| u16::from_be_bytes([c[0], c[1]])).collect();
        return String::from_utf16_lossy(&units);
    }
    String::from_utf8_lossy(n.body).into_owned()
}

/// Values of one attribute of a name.
fn name_parts(name: &Node, attr: &[u8]) -> Vec<String> {
    name.kids()
        .iter()
        .flat_map(|rdn| rdn.kids())
        .filter_map(|pair| {
            let k = pair.kids();
            (k.len() == 2 && k[0].body == attr).then(|| asn1_text(&k[1]))
        })
        .collect()
}

/// Common name, else organisation, else the address.
fn readable(name: &Node) -> String {
    [&[0x55, 4, 3][..], &[0x55, 4, 10], EMAIL_ADDRESS]
        .iter()
        .find_map(|a| name_parts(name, a).into_iter().next())
        .unwrap_or_default()
}

impl Cert {
    pub fn parse(der: &[u8]) -> Option<Cert> {
        let cert = Node::parse(der).filter(|n| n.tag == 0x30)?;
        let tbs = *cert.kids().first()?;
        let mut f = tbs.kids();
        if f.first()?.tag == 0xa0 {
            f.remove(0);
        }
        let [serial, _, issuer, validity, subject, spki, rest @ ..] = &f[..] else { return None };
        let dates = validity.kids();
        let exts: Vec<Node> = rest
            .iter()
            .find(|n| n.tag == 0xa3)
            .and_then(|n| n.kids().first().copied())
            .map(|n| n.kids())
            .unwrap_or_default();
        let ext = |id: &[u8]| {
            exts.iter().find_map(|e| {
                let k = e.kids();
                (k.first()?.body == id).then(|| k.last().map(|v| v.body))?
            })
        };
        let mut emails: Vec<String> = ext(EXT_ALT_NAME)
            .and_then(Node::parse)
            .map(|n| n.kids())
            .unwrap_or_default()
            .iter()
            .filter(|n| n.tag == 0x81)
            .map(asn1_text)
            .chain(name_parts(subject, EMAIL_ADDRESS))
            .map(|e| e.trim().to_lowercase())
            .filter(|e| e.contains('@') && !e.contains(char::is_whitespace))
            .collect();
        emails.sort();
        emails.dedup();
        // BIT STRING: unused bits, then digitalSignature, nonRepudiation, keyEncipherment, …
        let may_encrypt = ext(EXT_KEY_USAGE)
            .and_then(Node::parse)
            .is_none_or(|n| n.body.get(1).is_some_and(|b| b & 0x20 != 0));
        let key_kind = spki.kids().first()?.kids().first()?.body;
        Some(Cert {
            der: cert.raw.to_vec(),
            serial: serial.raw.to_vec(),
            issuer: issuer.raw.to_vec(),
            spki: spki.raw.to_vec(),
            key_id: ext(EXT_KEY_ID).and_then(Node::parse).map(|n| n.body.to_vec()),
            emails,
            name: readable(subject),
            issuer_name: readable(issuer),
            not_before: asn1_time(dates.first()?)?,
            not_after: asn1_time(dates.get(1)?)?,
            can_encrypt: may_encrypt && key_kind == RSA,
        })
    }

    /// From a file: PEM or DER.
    pub fn from_file(data: &[u8]) -> Option<Cert> {
        if let Some(c) = Cert::parse(data) {
            return Some(c);
        }
        let text = std::str::from_utf8(data).ok()?;
        let b64 = text.split("-----BEGIN CERTIFICATE-----").nth(1)?.split("-----END").next()?;
        let b64: String = b64.split_whitespace().collect();
        Cert::parse(&STANDARD.decode(b64).ok()?)
    }

    pub fn fingerprint(&self) -> String {
        hex::encode_upper(sha2::Sha256::digest(&self.der))
    }

    pub fn is_for(&self, address: &str) -> bool {
        self.emails.iter().any(|e| e.eq_ignore_ascii_case(address.trim()))
    }

    pub fn valid_at(&self, t: i64) -> bool {
        (self.not_before..=self.not_after).contains(&t)
    }

    /// Issuer and serial number, how CMS names a certificate.
    fn id(&self) -> Vec<u8> {
        seq(&[&self.issuer, &self.serial])
    }

    fn named_by(&self, id: &Node) -> bool {
        if id.tag & 0x80 != 0 {
            return self.key_id.as_deref() == Some(&id.bytes()[..]);
        }
        matches!(&id.kids()[..], [issuer, serial] if issuer.raw == self.issuer && serial.raw == self.serial)
    }

    /// Leads to an authority this computer or Mozilla trusts, and is meant for mail.
    fn trusted(&self, others: &[Cert], at: i64) -> bool {
        self.leads_to(roots(), others, at)
    }

    fn leads_to(&self, roots: &[TrustAnchor<'_>], others: &[Cert], at: i64) -> bool {
        let der = CertificateDer::from(&self.der[..]);
        let Ok(leaf) = webpki::EndEntityCert::try_from(&der) else { return false };
        let between: Vec<CertificateDer> =
            others.iter().filter(|c| c.der != self.der).map(|c| CertificateDer::from(&c.der[..])).collect();
        leaf.verify_for_usage(
            webpki::ALL_VERIFICATION_ALGS,
            roots,
            &between,
            UnixTime::since_unix_epoch(Duration::from_secs(at.max(0) as u64)),
            webpki::KeyUsage::required_if_present(EKU_EMAIL),
            None,
            None,
        )
        .is_ok()
    }
}

fn roots() -> &'static [TrustAnchor<'static>] {
    static ROOTS: LazyLock<Vec<TrustAnchor<'static>>> = LazyLock::new(|| {
        let mut all = webpki_roots::TLS_SERVER_ROOTS.to_vec();
        for c in rustls_native_certs::load_native_certs().certs {
            if let Ok(a) = webpki::anchor_from_trusted_cert(&c) {
                all.push(a.to_owned());
            }
        }
        all
    });
    &ROOTS
}

// ------------------------------------------------------------------ own keys

/// A certificate with its private key.
#[derive(Clone)]
pub struct Own {
    pub cert: Cert,
    /// The authorities between it and a root, sent along with every signature.
    pub chain: Vec<Cert>,
    /// PKCS#8
    pub key: Vec<u8>,
}

enum Signer {
    Rsa(RsaKeyPair),
    Ec(EcdsaKeyPair, bool),
}

impl Signer {
    fn load(cert: &Cert, key: &[u8]) -> Option<Signer> {
        let spki = Node::parse(&cert.spki)?;
        let alg = spki.kids().first()?.kids();
        if alg.first()?.body == EC_KEY {
            let p384 = alg.get(1)?.body == P384;
            let kind = if p384 {
                &ring::signature::ECDSA_P384_SHA384_ASN1_SIGNING
            } else {
                &ring::signature::ECDSA_P256_SHA256_ASN1_SIGNING
            };
            return Some(Signer::Ec(EcdsaKeyPair::from_pkcs8(kind, key, &ring::rand::SystemRandom::new()).ok()?, p384));
        }
        RsaKeyPair::from_pkcs8(key).ok().map(Signer::Rsa)
    }

    /// (digest, signature algorithm)
    fn kinds(&self) -> (&'static [u8], Vec<u8>) {
        match self {
            Signer::Rsa(_) => (SHA256, algorithm(RSA)),
            Signer::Ec(_, false) => (SHA256, seq(&[&oid(ECDSA_SHA256)])),
            Signer::Ec(_, true) => (SHA384, seq(&[&oid(ECDSA_SHA384)])),
        }
    }

    fn sign(&self, data: &[u8]) -> Option<Vec<u8>> {
        let rng = ring::rand::SystemRandom::new();
        match self {
            Signer::Rsa(k) => {
                let mut out = vec![0; k.public().modulus_len()];
                k.sign(&ring::signature::RSA_PKCS1_SHA256, &rng, data, &mut out).ok()?;
                Some(out)
            }
            Signer::Ec(k, _) => Some(k.sign(&rng, data).ok()?.as_ref().to_vec()),
        }
    }
}

impl Own {
    /// From a .p12 or .pfx file.
    pub fn from_p12(data: &[u8], password: &str) -> AppResult<Own> {
        let store = p12_keystore::KeyStore::from_pkcs12(data, password, p12_keystore::Pkcs12ImportPolicy::Relaxed)
            .map_err(|e| {
                tracing::info!("certificate file: {e}");
                AppError::bad("Wrong password, or not a certificate file (.p12 or .pfx)")
            })?;
        let (_, found) =
            store.private_key_chain().ok_or_else(|| AppError::bad("This file has no private key in it"))?;
        let key = found.key().as_der().to_vec();
        let mut certs: Vec<Cert> = found.certs().iter().filter_map(|c| Cert::parse(c.as_der())).collect();
        // the one that belongs to the key
        let at = certs
            .iter()
            .position(|c| {
                Signer::load(c, &key).is_some_and(|s| {
                    s.sign(b"test").is_some_and(|sig| {
                        let (digest, alg) = s.kinds();
                        let alg = Node::parse(&alg).unwrap();
                        check_signature(c, digest, &alg, b"test", &sig) == Some(true)
                    })
                })
            })
            .ok_or_else(|| AppError::bad("Cannot use this key. PeltyMail needs RSA with 2048 bits or more, or P-256 or P-384"))?;
        let cert = certs.remove(at);
        if cert.emails.is_empty() {
            return Err(AppError::bad("This certificate is not for an email address"));
        }
        Ok(Own { cert, chain: certs, key })
    }
}

// ------------------------------------------------------------------ writing

/// Content-Type, transfer encoding and body for a message or a part of one.
pub struct Wrapped {
    pub content_type: String,
    pub body: Vec<u8>,
}

fn hash(kind: &[u8], data: &[u8]) -> Option<Vec<u8>> {
    Some(match kind {
        k if k == SHA1 => sha1::Sha1::digest(data).to_vec(),
        k if k == SHA256 => sha2::Sha256::digest(data).to_vec(),
        k if k == SHA384 => sha2::Sha384::digest(data).to_vec(),
        k if k == SHA512 => sha2::Sha512::digest(data).to_vec(),
        _ => return None,
    })
}

/// multipart/signed around `entity`, a MIME part with its headers.
pub fn sign(entity: &[u8], own: &Own) -> AppResult<Wrapped> {
    let broken = || AppError::bad("Cannot sign with your certificate");
    let signer = Signer::load(&own.cert, &own.key).ok_or_else(broken)?;
    let (digest, sig_alg) = signer.kinds();
    let attr = |id: &[u8], value: &[u8]| seq(&[&oid(id), &tlv(0x31, value)]);
    let now = Utc::now().format("%y%m%d%H%M%SZ").to_string();
    let attrs = set(vec![
        attr(CONTENT_TYPE, &oid(DATA)),
        attr(MESSAGE_DIGEST, &tlv(4, &hash(digest, entity).ok_or_else(broken)?)),
        attr(SIGNING_TIME, &tlv(0x17, now.as_bytes())),
        attr(CAPABILITIES, &seq(&[&seq(&[&oid(AES256_CBC)])])),
    ]);
    let signature = signer.sign(&attrs).ok_or_else(broken)?;
    let mut in_place = attrs;
    in_place[0] = 0xa0;
    let digest_alg = seq(&[&oid(digest)]);
    let info = seq(&[&[2, 1, 1], &own.cert.id(), &digest_alg, &in_place, &sig_alg, &tlv(4, &signature)]);
    let certs: Vec<u8> =
        std::iter::once(&own.cert).chain(&own.chain).flat_map(|c| c.der.iter().copied()).collect();
    let signed = seq(&[
        &[2, 1, 1],
        &tlv(0x31, &digest_alg),
        &seq(&[&oid(DATA)]),
        &tlv(0xa0, &certs),
        &tlv(0x31, &info),
    ]);
    let cms = seq(&[&oid(SIGNED), &tlv(0xa0, &signed)]);

    let b = format!("pm-{}", uuid::Uuid::new_v4().simple());
    let mut body = format!("This is a signed message (S/MIME).\r\n\r\n--{b}\r\n").into_bytes();
    body.extend(entity);
    body.extend(
        format!(
            "\r\n--{b}\r\nContent-Type: application/pkcs7-signature; name=\"smime.p7s\"\r\n\
             Content-Transfer-Encoding: base64\r\n\
             Content-Disposition: attachment; filename=\"smime.p7s\"\r\n\r\n{}--{b}--\r\n",
            base64_lines(&cms)
        )
        .into_bytes(),
    );
    let micalg = if digest == SHA384 { "sha-384" } else { "sha-256" };
    Ok(Wrapped {
        content_type: format!(
            "multipart/signed; protocol=\"application/pkcs7-signature\"; micalg={micalg}; boundary=\"{b}\""
        ),
        body,
    })
}

fn base64_lines(data: &[u8]) -> String {
    let text = STANDARD.encode(data);
    text.as_bytes().chunks(76).map(|l| format!("{}\r\n", String::from_utf8_lossy(l))).collect()
}

/// Encrypts `entity` for all of `to`. AES-256 in CBC mode, which every mail program can read.
pub fn encrypt(entity: &[u8], to: &[Cert]) -> AppResult<Wrapped> {
    let (mut key, mut iv) = ([0u8; 32], [0u8; 16]);
    rand::rng().fill_bytes(&mut key);
    rand::rng().fill_bytes(&mut iv);
    let mut infos = vec![];
    for c in to {
        let sealed = rsa::PublicKey::from_public_key_der(&c.spki)
            .ok()
            .and_then(|k| k.encrypt(&mut rand::rng(), rsa::Pkcs1v15Encrypt, &key).ok())
            .ok_or_else(|| AppError::bad(format!("Cannot encrypt for the certificate of {}", c.name)))?;
        infos.push(seq(&[&[2, 1, 0], &c.id(), &algorithm(RSA), &tlv(4, &sealed)]));
    }
    infos.dedup();
    let secret = cbc::Encryptor::<aes::Aes256>::new(&key.into(), &iv.into()).encrypt_padded_vec::<Pkcs7>(entity);
    let enveloped = seq(&[
        &[2, 1, 0],
        &set(infos),
        &seq(&[&oid(DATA), &seq(&[&oid(AES256_CBC), &tlv(4, &iv)]), &tlv(0x80, &secret)]),
    ]);
    Ok(Wrapped {
        content_type: "application/pkcs7-mime; smime-type=enveloped-data; name=\"smime.p7m\"".into(),
        body: seq(&[&oid(ENVELOPED), &tlv(0xa0, &enveloped)]),
    })
}

// ------------------------------------------------------------------ reading

#[derive(Serialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Verdict {
    /// Untouched, and the signer is known.
    Valid,
    /// Untouched, but nobody we trust vouches for the signer.
    UnknownIssuer,
    /// Untouched, but signed by someone other than the sender.
    OtherSigner,
    /// Changed after signing.
    Changed,
    /// Signed in a way we cannot check, or that is not safe any more.
    Unsupported,
}

#[derive(Serialize, Clone, Debug)]
pub struct Signature {
    pub verdict: Verdict,
    pub name: String,
    pub email: String,
    pub issuer: String,
    pub fingerprint: String,
    /// The certificate had run out when the message arrived.
    pub expired: bool,
    #[serde(skip)]
    pub cert: Option<Cert>,
    /// All certificates that came along.
    #[serde(skip)]
    pub others: Vec<Cert>,
}

#[derive(Serialize, Clone, Debug, Default)]
pub struct Info {
    pub encrypted: bool,
    /// Why it could not be decrypted.
    pub error: Option<String>,
    pub signature: Option<Signature>,
}

/// Header block and body of a message or a part.
fn split(entity: &[u8]) -> (&[u8], &[u8]) {
    if entity.starts_with(b"\r\n") {
        return (b"", &entity[2..]);
    }
    let mut i = 0;
    while let Some(n) = entity[i..].iter().position(|b| *b == b'\n') {
        i += n + 1;
        let left = &entity[i..];
        if left.starts_with(b"\r\n") {
            return (&entity[..i], &left[2..]);
        }
        if left.starts_with(b"\n") {
            return (&entity[..i], &left[1..]);
        }
    }
    (entity, b"")
}

/// Header fields with their folded lines.
fn fields(head: &[u8]) -> Vec<&[u8]> {
    let mut out = vec![];
    let (mut start, mut i) = (0, 0);
    while let Some(n) = head[i..].iter().position(|b| *b == b'\n') {
        i += n + 1;
        if !matches!(head.get(i), Some(b' ' | b'\t')) {
            out.push(&head[start..i]);
            start = i;
        }
    }
    if start < head.len() {
        out.push(&head[start..]);
    }
    out
}

fn is_content_field(f: &[u8]) -> bool {
    f.get(..8).is_some_and(|p| p.eq_ignore_ascii_case(b"content-"))
}

/// `outer`'s own headers with the content of `inner`. Other headers inside are ignored, or a
/// signed part could change who the message seems to be from.
fn replace_content(outer: &[u8], inner: &[u8]) -> Vec<u8> {
    let (head, _) = split(outer);
    let (inner_head, body) = split(inner);
    let mut out: Vec<u8> = vec![];
    for f in fields(head).into_iter().filter(|f| !is_content_field(f)) {
        out.extend(f);
    }
    if !out.is_empty() && !out.ends_with(b"\n") {
        out.extend(b"\r\n");
    }
    for f in fields(inner_head).into_iter().filter(|f| is_content_field(f)) {
        out.extend(f);
        if !f.ends_with(b"\n") {
            out.extend(b"\r\n");
        }
    }
    out.extend(b"\r\n");
    out.extend(body);
    out
}

enum Kind {
    /// The signed part exactly as it was signed, and the signature.
    Detached(Vec<u8>, Vec<u8>),
    Cms(Vec<u8>),
}

/// The body without its transfer encoding.
fn decoded(entity: &[u8]) -> Vec<u8> {
    let (head, body) = split(entity);
    let base64 = fields(head).iter().any(|f| {
        let f = String::from_utf8_lossy(f).to_lowercase();
        f.starts_with("content-transfer-encoding:") && f.contains("base64")
    });
    if !base64 {
        return body.to_vec();
    }
    let clean: Vec<u8> =
        body.iter().copied().filter(|b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'/' | b'=')).collect();
    STANDARD.decode(clean).unwrap_or_default()
}

fn find(hay: &[u8], needle: &[u8]) -> Option<usize> {
    hay.windows(needle.len()).position(|w| w == needle)
}

fn kind(raw: &[u8]) -> Option<Kind> {
    let (head, body) = split(raw);
    let mut only_head = head.to_vec();
    only_head.extend(b"\r\n");
    let msg = MessageParser::default().parse(&only_head)?;
    let ct = msg.content_type()?;
    let full = format!("{}/{}", ct.ctype(), ct.subtype().unwrap_or_default()).to_lowercase();
    let name = ct.attribute("name").unwrap_or_default().to_lowercase();
    match full.as_str() {
        "application/pkcs7-mime" | "application/x-pkcs7-mime" => Some(Kind::Cms(decoded(raw))),
        "application/octet-stream" if name.ends_with(".p7m") => Some(Kind::Cms(decoded(raw))),
        "multipart/signed" => {
            if !ct.attribute("protocol").unwrap_or_default().to_lowercase().contains("pkcs7") {
                return None;
            }
            let line = format!("--{}", ct.attribute("boundary")?);
            let line = line.as_bytes();
            let mut at = if body.starts_with(line) {
                0
            } else {
                find(body, &[b"\n", line].concat())? + 1
            };
            at += body[at..].iter().position(|b| *b == b'\n')? + 1;
            let len = find(&body[at..], &[b"\n", line].concat())?;
            let part = &body[at..at + len];
            let after = &body[at + len + 1..];
            let after = &after[after.iter().position(|b| *b == b'\n')? + 1..];
            let end = find(after, &[b"\n", line].concat()).unwrap_or(after.len());
            let part = part.strip_suffix(b"\r").unwrap_or(part);
            Some(Kind::Detached(part.to_vec(), decoded(&after[..end])))
        }
        _ => None,
    }
}

pub fn is_smime(raw: &[u8]) -> bool {
    kind(raw).is_some()
}

/// Decrypts and checks a message. Gives it back the way it looked before, for the usual parser.
/// None when it has nothing to do with S/MIME.
pub fn open(raw: &[u8], date: Option<i64>, keys: &[Own], known: &[String]) -> Option<(Vec<u8>, Info)> {
    let from = MessageParser::default()
        .parse(raw)?
        .from()
        .and_then(|a| a.first().and_then(|a| a.address().map(str::to_lowercase)))
        .unwrap_or_default();
    let now = Utc::now().timestamp();
    // when it arrived, so an old message stays valid after the certificate has run out
    let at = date.unwrap_or(now).min(now);
    let mut info = Info::default();
    let mut current = raw.to_vec();
    // signed inside encrypted, and sometimes signed once more around
    for _ in 0..4 {
        let Some(k) = kind(&current) else { break };
        let inner = match k {
            Kind::Detached(part, sig) => {
                info.signature = Some(verify(&sig, Some(&part), &from, at, known).0);
                part
            }
            Kind::Cms(data) => match content_kind(&data) {
                Some(SIGNED) => {
                    let (sig, content) = verify(&data, None, &from, at, known);
                    info.signature = Some(sig);
                    match content {
                        Some(c) => c,
                        None => break,
                    }
                }
                Some(ENVELOPED | AUTH_ENVELOPED) => {
                    info.encrypted = true;
                    // a signature around an encrypted message says nothing about who wrote it
                    info.signature = None;
                    match decrypt(&data, keys) {
                        Ok(c) => c,
                        Err(e) => {
                            info.error = Some(e.into());
                            break;
                        }
                    }
                }
                _ => {
                    info.error = Some("This S/MIME message is damaged or of an unknown kind.".into());
                    break;
                }
            },
        };
        current = replace_content(&current, &inner);
    }
    (info.encrypted || info.signature.is_some() || info.error.is_some()).then_some((current, info))
}

fn content_kind(cms: &[u8]) -> Option<&[u8]> {
    Some(Node::parse(cms)?.kids().first()?.body)
}

fn cms_content(cms: &[u8]) -> Option<Node<'_>> {
    Node::parse(cms)?.kids().get(1)?.kids().first().copied()
}

fn decrypt(cms: &[u8], keys: &[Own]) -> Result<Vec<u8>, &'static str> {
    const DAMAGED: &str = "This encrypted message is damaged.";
    const NO_KEY: &str = "Encrypted for a certificate you have not added here. Import it under Settings → Encryption.";
    let auth = content_kind(cms) == Some(AUTH_ENVELOPED);
    let parts = cms_content(cms).ok_or(DAMAGED)?.kids();
    let at = parts.iter().position(|n| n.tag == 0x31).ok_or(DAMAGED)?;
    let content = parts.get(at + 1).ok_or(DAMAGED)?.kids();
    let [_, alg, secret] = &content[..] else { return Err(DAMAGED) };
    let secret = secret.bytes();
    let alg = alg.kids();
    let [cipher, params, ..] = &alg[..] else { return Err(DAMAGED) };

    let mut mine = false;
    for info in parts[at].kids().iter().filter(|i| i.tag == 0x30) {
        let f = info.kids();
        let [_, id, key_alg, sealed, ..] = &f[..] else { continue };
        for own in keys.iter().filter(|o| o.cert.named_by(id)) {
            mine = true;
            let Ok(rsa) = rsa::PrivateKey::from_pkcs8_der(&own.key) else { continue };
            let Some(kind) = key_alg.kids().first().map(|n| n.body) else { continue };
            let sealed = sealed.bytes();
            let key = if kind == RSA_OAEP {
                // the hash is SHA-1 unless named
                let named = key_alg.kids().get(1).and_then(|p| {
                    let h = p.kids().into_iter().find(|n| n.tag == 0xa0)?;
                    Some(h.kids().first()?.kids().first()?.body)
                });
                match named {
                    Some(SHA256) => rsa.decrypt(rsa::Oaep::<sha2::Sha256>::new(), &sealed),
                    Some(SHA384) => rsa.decrypt(rsa::Oaep::<sha2::Sha384>::new(), &sealed),
                    Some(SHA512) => rsa.decrypt(rsa::Oaep::<sha2::Sha512>::new(), &sealed),
                    _ => rsa.decrypt(rsa::Oaep::<sha1::Sha1>::new(), &sealed),
                }
            } else {
                rsa.decrypt(rsa::Pkcs1v15Encrypt, &sealed)
            };
            let Ok(key) = key else { continue };
            let plain = if auth {
                let extra = parts.iter().skip(at + 2).find(|n| n.tag == 0xa1).map(|n| tlv(0x31, n.body));
                let mac = parts.iter().skip(at + 2).find(|n| n.tag & 0x1f == 4).map(|n| n.bytes()).unwrap_or_default();
                gcm(cipher.body, &key, params, &secret, &mac, &extra.unwrap_or_default())
            } else {
                cbc_open(cipher.body, &key, &params.bytes(), &secret)
            };
            if let Some(p) = plain {
                return Ok(p);
            }
        }
    }
    Err(if mine { DAMAGED } else { NO_KEY })
}

fn cbc_open(cipher: &[u8], key: &[u8], iv: &[u8], data: &[u8]) -> Option<Vec<u8>> {
    fn run<C: KeyIvInit + BlockModeDecrypt>(key: &[u8], iv: &[u8], data: &[u8]) -> Option<Vec<u8>> {
        C::new_from_slices(key, iv).ok()?.decrypt_padded_vec::<Pkcs7>(data).ok()
    }
    if cipher == DES3_CBC {
        return run::<cbc::Decryptor<des::TdesEde3>>(key, iv, data);
    }
    match cipher.strip_prefix(AES)? {
        [2] => run::<cbc::Decryptor<aes::Aes128>>(key, iv, data),
        [22] => run::<cbc::Decryptor<aes::Aes192>>(key, iv, data),
        [42] => run::<cbc::Decryptor<aes::Aes256>>(key, iv, data),
        _ => None,
    }
}

fn gcm(cipher: &[u8], key: &[u8], params: &Node, data: &[u8], mac: &[u8], aad: &[u8]) -> Option<Vec<u8>> {
    use aes_gcm::{
        AesGcm, KeyInit, Nonce,
        aead::{Aead, Payload, consts::U12},
    };
    let nonce = params.kids().first()?.bytes();
    let nonce = Nonce::<U12>::try_from(&nonce[..]).ok()?;
    if mac.len() != 16 {
        return None;
    }
    let msg = [data, mac].concat();
    let msg = Payload { msg: &msg, aad };
    match cipher.strip_prefix(AES)? {
        [6] => AesGcm::<aes::Aes128, U12>::new_from_slice(key).ok()?.decrypt(&nonce, msg).ok(),
        [26] => AesGcm::<aes::Aes192, U12>::new_from_slice(key).ok()?.decrypt(&nonce, msg).ok(),
        [46] => AesGcm::<aes::Aes256, U12>::new_from_slice(key).ok()?.decrypt(&nonce, msg).ok(),
        _ => None,
    }
}

/// RSA-PSS with any salt length: ring only takes one as long as the hash, but older OpenSSL
/// versions use the longest that fits.
fn check_pss(spki: &[u8], digest: &[u8], params: &Node, data: &[u8], sig: &[u8]) -> Option<bool> {
    use rsa::{Pss, traits::PublicKeyParts};
    let params = params.kids();
    let param = |tag: u8| params.iter().find(|n| n.tag == tag).and_then(|n| n.kids().first().copied());
    // both default to SHA-1, which we do not accept
    let hashed_with = param(0xa0)?.kids().first()?.body;
    let mask = param(0xa1)?.kids().get(1)?.kids().first()?.body;
    if hashed_with != digest || mask != digest {
        return None;
    }
    let salt = match param(0xa2) {
        Some(n) if n.body.len() <= 2 => n.body.iter().fold(0usize, |l, b| l << 8 | *b as usize),
        Some(_) => return None,
        None => 20,
    };
    let key = rsa::PublicKey::from_public_key_der(spki).ok().filter(|k| k.size() >= 256)?;
    let sum = hash(digest, data)?;
    let ok = match digest {
        SHA256 => key.verify(Pss::<sha2::Sha256>::new_with_salt(salt), &sum, sig),
        SHA384 => key.verify(Pss::<sha2::Sha384>::new_with_salt(salt), &sum, sig),
        SHA512 => key.verify(Pss::<sha2::Sha512>::new_with_salt(salt), &sum, sig),
        _ => return None,
    };
    Some(ok.is_ok())
}

/// None: this kind of signature cannot be checked.
fn check_signature(cert: &Cert, digest: &[u8], alg: &Node, data: &[u8], sig: &[u8]) -> Option<bool> {
    use webpki::ring as v;
    let der = CertificateDer::from(&cert.der[..]);
    let leaf = webpki::EndEntityCert::try_from(&der).ok()?;
    let spki = Node::parse(&cert.spki)?;
    let key = spki.kids().first()?.kids().first()?.body.to_vec();
    if alg.kids().first()?.body == RSA_PSS {
        return check_pss(&cert.spki, digest, alg.kids().get(1)?, data, sig);
    }
    let try_these: &[&dyn SignatureVerificationAlgorithm] = match (&key[..], digest) {
        (RSA, SHA256) => &[v::RSA_PKCS1_2048_8192_SHA256],
        (RSA, SHA384) => &[v::RSA_PKCS1_2048_8192_SHA384],
        (RSA, SHA512) => &[v::RSA_PKCS1_2048_8192_SHA512],
        (EC_KEY, SHA256) => &[v::ECDSA_P256_SHA256, v::ECDSA_P384_SHA256],
        (EC_KEY, SHA384) => &[v::ECDSA_P256_SHA384, v::ECDSA_P384_SHA384],
        _ => return None,
    };
    let mut fits = false;
    for a in try_these {
        match leaf.verify_signature(*a, data, sig) {
            Ok(()) => return Some(true),
            Err(webpki::Error::InvalidSignatureForPublicKey) => fits = true,
            Err(_) => {}
        }
    }
    fits.then_some(false)
}

/// Checks a signature over `part`, or over the content inside, which is returned too.
fn verify(cms: &[u8], part: Option<&[u8]>, from: &str, at: i64, known: &[String]) -> (Signature, Option<Vec<u8>>) {
    let mut out = Signature {
        verdict: Verdict::Unsupported,
        name: String::new(),
        email: String::new(),
        issuer: String::new(),
        fingerprint: String::new(),
        expired: false,
        cert: None,
        others: vec![],
    };
    let Some(signed) = cms_content(cms) else { return (out, None) };
    let f = signed.kids();
    let content = match part {
        Some(_) => None,
        None => f
            .iter()
            .find(|n| n.tag == 0x30)
            .and_then(|n| n.kids().get(1).copied())
            .and_then(|n| n.kids().first().map(|c| c.bytes())),
    };
    let Some(data) = part.or(content.as_deref()) else { return (out, None) };
    let certs: Vec<Cert> = f
        .iter()
        .find(|n| n.tag == 0xa0)
        .map(|n| n.kids())
        .unwrap_or_default()
        .iter()
        .take(20)
        .filter_map(|n| Cert::parse(n.raw))
        .collect();
    let signers = f.last().filter(|n| n.tag == 0x31).map(|n| n.kids()).unwrap_or_default();
    // several people may have signed: the sender counts
    let found: Vec<(Cert, Option<bool>)> =
        signers.iter().take(5).filter_map(|s| check_signer(s, &certs, data)).collect();
    let best = found.iter().find(|(c, _)| c.is_for(from)).or(found.first()).cloned();
    if let Some((cert, ok)) = best {
        out.name = cert.name.clone();
        out.email = cert.emails.first().cloned().unwrap_or_default();
        out.issuer = cert.issuer_name.clone();
        out.fingerprint = cert.fingerprint();
        out.expired = !cert.valid_at(at);
        out.verdict = match ok {
            None => Verdict::Unsupported,
            Some(false) => Verdict::Changed,
            Some(true) if !cert.is_for(from) => Verdict::OtherSigner,
            Some(true) if cert.valid_at(at) && (known.contains(&out.fingerprint) || cert.trusted(&certs, at)) => {
                Verdict::Valid
            }
            Some(true) => Verdict::UnknownIssuer,
        };
        if cert.is_for(from) && out.email != from {
            out.email = from.to_string();
        }
        out.cert = Some(cert);
        out.others = certs;
    }
    (out, content)
}

fn check_signer(info: &Node, certs: &[Cert], data: &[u8]) -> Option<(Cert, Option<bool>)> {
    let f = info.kids();
    let [_, id, digest, rest @ ..] = &f[..] else { return None };
    let cert = certs.iter().find(|c| c.named_by(id))?.clone();
    let digest = digest.kids().first()?.body;
    let attrs = rest.first().filter(|n| n.tag == 0xa0);
    let rest = &rest[attrs.is_some() as usize..];
    let [alg, sig, ..] = rest else { return None };
    let sig = sig.bytes();
    let Some(attrs) = attrs else {
        let ok = check_signature(&cert, digest, alg, data, &sig);
        return Some((cert, ok));
    };
    let said = attrs.kids().iter().find_map(|a| {
        let k = a.kids();
        (k.first()?.body == MESSAGE_DIGEST).then(|| k.get(1)?.kids().first().map(|v| v.bytes()))?
    })?;
    let ok = check_signature(&cert, digest, alg, &tlv(0x31, attrs.body), &sig);
    // some servers change the line ends on the way
    let same = hash(digest, data)? == said || hash(digest, &with_crlf(data))? == said;
    Some((cert, ok.map(|ok| ok && same)))
}

fn with_crlf(data: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(data.len() + data.len() / 40);
    for (i, b) in data.iter().enumerate() {
        if *b == b'\n' && (i == 0 || data[i - 1] != b'\r') {
            out.push(b'\r');
        }
        out.push(*b);
    }
    out
}

/// The certificates of the sender to keep, so that we can encrypt for them.
pub fn worth_keeping(sig: &Signature, at: i64) -> Vec<Cert> {
    let Some(signer) = &sig.cert else { return vec![] };
    // some people have one certificate to sign and another to receive
    let mut out: Vec<Cert> = sig
        .others
        .iter()
        .filter(|c| c.der != signer.der && c.can_encrypt && c.is_for(&sig.email) && c.trusted(&sig.others, at))
        .cloned()
        .collect();
    out.push(signer.clone());
    out
}

#[cfg(test)]
pub(crate) mod tests {
    use std::{path::Path, process::Command};

    use super::*;

    /// Runs the openssl program, the other side in these tests.
    pub(crate) fn openssl(dir: &Path, args: &str) {
        let out = Command::new("openssl").current_dir(dir).args(args.split(' ')).output().unwrap();
        assert!(out.status.success(), "openssl {args}: {}", String::from_utf8_lossy(&out.stderr));
        const WINDOWS: bool = cfg!(windows);
        // on Windows it writes mail as text, which turns every \r\n into \r\r\n
        let file = args.starts_with("cms ").then(|| args.split_once(" -out ")).flatten();
        if let (true, Some((_, rest))) = (WINDOWS, file) {
            let file = dir.join(rest.split(' ').next().unwrap());
            let bytes = std::fs::read(&file).unwrap();
            let fixed: Vec<u8> = (0..bytes.len()).filter(|&i| !bytes[i..].starts_with(b"\r\r\n")).map(|i| bytes[i]).collect();
            std::fs::write(&file, fixed).unwrap();
        }
    }

    pub(crate) fn person(dir: &Path, who: &str, key: &str) {
        let ext = format!("subjectAltName=email:{who}@example.test\nextendedKeyUsage=emailProtection\nbasicConstraints=CA:FALSE\nsubjectKeyIdentifier=hash\n");
        std::fs::write(dir.join(format!("{who}.ext")), ext).unwrap();
        openssl(dir, &format!("req -newkey {key} -nodes -keyout {who}.key -out {who}.csr -subj /CN={who}"));
        openssl(dir, &format!("x509 -req -in {who}.csr -CA ca.pem -CAkey ca.key -CAcreateserial -days 30 -extfile {who}.ext -out {who}.pem"));
        openssl(dir, &format!("pkcs12 -export -inkey {who}.key -in {who}.pem -certfile ca.pem -passout pass:secret -out {who}.p12"));
    }

    fn message(from: &str, w: &Wrapped, base64: bool) -> Vec<u8> {
        let mut m = format!("From: {from}\r\nSubject: Hi\r\nMIME-Version: 1.0\r\nContent-Type: {}\r\n", w.content_type).into_bytes();
        if base64 {
            m.extend(b"Content-Transfer-Encoding: base64\r\n\r\n");
            m.extend(base64_lines(&w.body).into_bytes());
        } else {
            m.extend(b"\r\n");
            m.extend(&w.body);
        }
        m
    }

    #[test]
    fn works_with_openssl_in_both_directions() {
        if Command::new("openssl").arg("version").output().is_err() {
            eprintln!("no openssl program, skipped");
            return;
        }
        let dir = std::env::temp_dir().join(format!("pm-smime-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir(&dir).unwrap();
        let d = &dir;
        openssl(d, "req -x509 -newkey rsa:2048 -nodes -keyout ca.key -out ca.pem -days 30 -subj /CN=Test-CA");
        person(d, "ana", "rsa:2048");
        person(d, "bo", "rsa:3072");
        person(d, "eve", "ec -pkeyopt ec_paramgen_curve:P-256");
        person(d, "max", "ec -pkeyopt ec_paramgen_curve:P-384");
        let load = |who: &str| Own::from_p12(&std::fs::read(d.join(format!("{who}.p12"))).unwrap(), "secret").unwrap();
        let (ana, bo, eve, max) = (load("ana"), load("bo"), load("eve"), load("max"));
        // the way old Windows versions export
        openssl(d, "pkcs12 -export -certpbe PBE-SHA1-3DES -keypbe PBE-SHA1-3DES -macalg sha1 -inkey ana.key -in ana.pem -passout pass:secret -out old.p12");
        assert_eq!(load("old").cert.fingerprint(), ana.cert.fingerprint());
        // still older, with RC2; not every openssl can write it
        let rc2 = "pkcs12 -export -legacy -inkey ana.key -in ana.pem -passout pass:secret -out rc2.p12";
        if Command::new("openssl").current_dir(d).args(rc2.split(' ')).output().unwrap().status.success() {
            assert_eq!(load("rc2").cert.fingerprint(), ana.cert.fingerprint());
        }
        assert!(Own::from_p12(&std::fs::read(d.join("ana.p12")).unwrap(), "wrong").is_err());
        assert_eq!(ana.cert.emails, ["ana@example.test"]);
        assert_eq!((ana.cert.name.as_str(), ana.cert.issuer_name.as_str()), ("ana", "Test-CA"));
        assert!(ana.cert.can_encrypt && !eve.cert.can_encrypt);
        assert_eq!(ana.chain.len(), 1);

        let now = Utc::now().timestamp();
        let ca = CertificateDer::from(ana.chain[0].der.clone());
        let anchor = [webpki::anchor_from_trusted_cert(&ca).unwrap()];
        assert!(ana.cert.leads_to(&anchor, &[], now) && !ana.cert.leads_to(&anchor, &[], now + 40 * 86_400));
        assert!(!ana.cert.trusted(&ana.chain, now));

        let entity = b"Content-Type: text/plain; charset=utf-8\r\n\r\nSecret words\r\n";
        std::fs::write(d.join("entity"), entity).unwrap();
        let words = |m: &[u8]| MessageParser::default().parse(m).unwrap().body_text(0).unwrap().trim().to_string();
        let known = [ana.cert.fingerprint(), eve.cert.fingerprint(), max.cert.fingerprint()];

        // ours, read by openssl and by us
        for own in [&ana, &eve, &max] {
            let who = &own.cert.name;
            let m = message(&format!("{who}@example.test"), &sign(entity, own).unwrap(), false);
            std::fs::write(d.join("m"), &m).unwrap();
            openssl(d, "cms -verify -in m -CAfile ca.pem -out plain");
            assert_eq!(std::fs::read(d.join("plain")).unwrap(), entity);
            let (opened, info) = open(&m, None, &[], &known).unwrap();
            let sig = info.signature.unwrap();
            assert_eq!((sig.verdict, words(&opened).as_str()), (Verdict::Valid, "Secret words"), "{who}");
            assert!(MessageParser::default().parse(&opened).unwrap().attachments().next().is_none());
            let verdict = |m: &[u8], known: &[String]| open(m, None, &[], known).unwrap().1.signature.unwrap().verdict;
            assert_eq!(verdict(&m, &[]), Verdict::UnknownIssuer);
            let text = String::from_utf8(m).unwrap();
            assert_eq!(verdict(text.replace("Secret", "Public").as_bytes(), &known), Verdict::Changed);
            assert_eq!(verdict(text.replace(&format!("From: {who}"), "From: boss").as_bytes(), &known), Verdict::OtherSigner);
            assert_eq!(verdict(text.replace("\r\n", "\n").as_bytes(), &known), Verdict::Valid);
        }
        let m = message("ana@example.test", &encrypt(entity, &[ana.cert.clone(), bo.cert.clone()]).unwrap(), true);
        std::fs::write(d.join("m"), &m).unwrap();
        openssl(d, "cms -decrypt -in m -recip bo.pem -inkey bo.key -out plain");
        assert_eq!(std::fs::read(d.join("plain")).unwrap(), entity);
        let (opened, info) = open(&m, None, std::slice::from_ref(&bo), &[]).unwrap();
        assert!(info.encrypted && info.error.is_none() && info.signature.is_none());
        assert_eq!(words(&opened), "Secret words");
        let (_, info) = open(&m, None, std::slice::from_ref(&eve), &[]).unwrap();
        assert!(info.error.unwrap().contains("have not added"));

        // openssl's, read by us: with unknown lengths (BER), old and new ciphers, signed inside
        openssl(d, "cms -sign -in entity -signer ana.pem -inkey ana.key -nodetach -outform SMIME -out opaque");
        openssl(d, "cms -sign -in entity -signer ana.pem -inkey ana.key -keyopt rsa_padding_mode:pss -keyopt rsa_pss_saltlen:digest -out detached");
        openssl(d, "cms -sign -in entity -signer ana.pem -inkey ana.key -keyopt rsa_padding_mode:pss -keyopt rsa_pss_saltlen:max -out salted");
        let from = |f: &str| [b"From: Ana <ana@example.test>\r\n".to_vec(), std::fs::read(d.join(f)).unwrap()].concat();
        for f in ["opaque", "detached", "salted"] {
            let forged = String::from_utf8(from(f)).unwrap().replace("Secret", "Public");
            if f != "opaque" {
                let info = open(forged.as_bytes(), None, &[], &known).unwrap().1;
                assert_eq!(info.signature.unwrap().verdict, Verdict::Changed, "{f}");
            }
            let (opened, info) = open(&from(f), None, &[], &known).unwrap();
            assert_eq!(info.signature.unwrap().verdict, Verdict::Valid, "{f}");
            assert_eq!(words(&opened), "Secret words");
        }
        for how in ["-aes128", "-aes256 -stream", "-des3 -stream", "-aes-256-gcm", "-aes256 -keyopt rsa_padding_mode:oaep", "-aes256 -keyid"] {
            let (cipher, key) = how.split_once(" -keyopt").map_or((how, String::new()), |(a, b)| (a, format!(" -keyopt{b}")));
            openssl(d, &format!("cms -encrypt -in opaque {cipher} -out m -recip bo.pem{key}"));
            let (opened, info) = open(&from("m"), None, std::slice::from_ref(&bo), &known).unwrap();
            assert!(info.encrypted && info.error.is_none(), "{how}: {:?}", info.error);
            assert_eq!(info.signature.unwrap().verdict, Verdict::Valid, "{how}");
            assert_eq!(words(&opened), "Secret words", "{how}");
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_signed_part_cannot_change_the_sender() {
        let m = replace_content(
            b"From: a@x.test\r\nContent-Type: multipart/signed;\r\n boundary=b\r\nSubject: One\r\n\r\nold",
            b"From: boss@x.test\r\nContent-Type: text/plain\r\nSubject: Two\r\n\r\nnew",
        );
        assert_eq!(m, b"From: a@x.test\r\nSubject: One\r\nContent-Type: text/plain\r\n\r\nnew");
    }

    #[test]
    fn garbage_is_no_problem() {
        for m in ["", "\r\n", "Content-Type: application/pkcs7-mime\r\n\r\n0garbage", "Content-Type: multipart/signed; protocol=pkcs7; boundary=b\r\n\r\n--b", "Content-Type: multipart/signed; protocol=pkcs7; boundary=b\r\n\r\n--b\r\nx\r\n--b\r\n\r\ny\r\n--b--"] {
            open(m.as_bytes(), None, &[], &[]);
        }
        let deep = [0x30u8, 0x80].repeat(100_000);
        assert!(Node::parse(&deep).is_none());
        assert!(Node::parse(&[0x30, 0x84, 0xff, 0xff, 0xff, 0xff, 1]).is_none());
    }
}
