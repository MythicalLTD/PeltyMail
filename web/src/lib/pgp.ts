/** Browser OpenPGP helpers. Private keys stay in localStorage; public keys go to the server. */

import * as openpgp from 'openpgp';

const STORAGE = 'peltymail_pgp_private';

export type PgpKeyPair = {
  publicArmored: string;
  privateArmored: string;
  fingerprint: string;
  email: string;
};

export type PgpSigStatus = 'valid' | 'invalid' | 'unsigned' | 'unknown';

export type PgpDecryptResult = {
  text: string;
  signature: PgpSigStatus;
  fingerprint?: string;
};

/** Generate a browser-stored OpenPGP keypair; public armored text is uploaded to the server. */
export async function generateKeyPair(email: string, name: string): Promise<PgpKeyPair> {
  const { privateKey, publicKey } = await openpgp.generateKey({
    type: 'curve25519',
    userIDs: [{ name: name || email, email }],
    format: 'armored',
  });
  const pub = await openpgp.readKey({ armoredKey: publicKey });
  const pair: PgpKeyPair = {
    publicArmored: publicKey,
    privateArmored: privateKey,
    fingerprint: pub.getFingerprint().toUpperCase(),
    email,
  };
  localStorage.setItem(STORAGE, JSON.stringify(pair));
  return pair;
}

export function loadLocalKey(): PgpKeyPair | null {
  try {
    const raw = localStorage.getItem(STORAGE);
    return raw ? (JSON.parse(raw) as PgpKeyPair) : null;
  } catch {
    return null;
  }
}

async function localPrivateKey() {
  const local = loadLocalKey();
  if (!local) throw new Error('No private key on this device. Create one under Settings → Encryption');
  return openpgp.readPrivateKey({ armoredKey: local.privateArmored });
}

export async function encryptText(plaintext: string, recipientArmored: string): Promise<string> {
  const encryptionKeys = await openpgp.readKey({ armoredKey: recipientArmored });
  const encrypted = await openpgp.encrypt({
    message: await openpgp.createMessage({ text: plaintext }),
    encryptionKeys,
    format: 'armored',
  });
  return encrypted as string;
}

/** Encrypt and sign for a recipient (armored PGP message). */
export async function signAndEncrypt(plaintext: string, recipientArmored: string): Promise<string> {
  const encryptionKeys = await openpgp.readKey({ armoredKey: recipientArmored });
  const signingKeys = await localPrivateKey();
  const encrypted = await openpgp.encrypt({
    message: await openpgp.createMessage({ text: plaintext }),
    encryptionKeys,
    signingKeys,
    format: 'armored',
  });
  return encrypted as string;
}

/** Clearsigned message (sign-only). */
export async function signText(plaintext: string): Promise<string> {
  const signingKeys = await localPrivateKey();
  const signed = await openpgp.sign({
    message: await openpgp.createMessage({ text: plaintext }),
    signingKeys,
    format: 'armored',
  });
  return signed as string;
}

export async function decryptText(armored: string): Promise<string> {
  const r = await decryptAndVerify(armored);
  return r.text;
}

export async function decryptAndVerify(
  armored: string,
  verificationArmored?: string | null,
): Promise<PgpDecryptResult> {
  const local = loadLocalKey();
  if (!local) throw new Error('No local private key');
  const decryptionKeys = await openpgp.readPrivateKey({ armoredKey: local.privateArmored });
  const message = await openpgp.readMessage({ armoredMessage: armored });
  let verificationKeys: openpgp.Key[] | undefined;
  if (verificationArmored) {
    try {
      verificationKeys = [await openpgp.readKey({ armoredKey: verificationArmored })];
    } catch {
      verificationKeys = undefined;
    }
  }
  const { data, signatures } = await openpgp.decrypt({
    message,
    decryptionKeys,
    verificationKeys,
    format: 'utf8',
  });
  return {
    text: data as string,
    signature: await signatureStatus(signatures, !!verificationKeys?.length),
    fingerprint: verificationKeys?.[0]?.getFingerprint().toUpperCase(),
  };
}

/** Verify a clearsigned message. */
export async function verifyClearsigned(
  armored: string,
  verificationArmored?: string | null,
): Promise<PgpDecryptResult> {
  const message = await openpgp.readCleartextMessage({ cleartextMessage: armored });
  if (!verificationArmored) {
    return { text: message.getText(), signature: 'unknown' };
  }
  const verificationKeys = [await openpgp.readKey({ armoredKey: verificationArmored })];
  const { data, signatures } = await openpgp.verify({
    message,
    verificationKeys,
    format: 'utf8',
  });
  return {
    text: typeof data === 'string' ? data : new TextDecoder().decode(data as Uint8Array),
    signature: await signatureStatus(signatures, true),
    fingerprint: verificationKeys[0]?.getFingerprint().toUpperCase(),
  };
}

async function signatureStatus(
  signatures: { verified?: Promise<true> }[] | undefined,
  expected: boolean,
): Promise<PgpSigStatus> {
  if (!expected) return 'unsigned';
  if (!signatures?.length) return 'unsigned';
  try {
    await signatures[0]?.verified;
    return 'valid';
  } catch {
    return 'invalid';
  }
}

export function looksEncrypted(text: string | null | undefined) {
  return !!text && /BEGIN PGP MESSAGE/.test(text);
}

export function looksClearsigned(text: string | null | undefined) {
  return !!text && /BEGIN PGP SIGNED MESSAGE/.test(text);
}

export function looksPgpMimeEncrypted(attachments: { content_type: string; filename?: string }[]) {
  return attachments.some((a) => /pgp-encrypted/i.test(a.content_type));
}

export function looksPgpMimeSigned(attachments: { content_type: string }[]) {
  return attachments.some((a) => /pgp-signature/i.test(a.content_type));
}

function randomBoundary() {
  return `pelty${Math.random().toString(36).slice(2)}${Date.now().toString(36)}`;
}

/** RFC 3156 multipart/encrypted wrapper around an armored PGP message. */
export function buildPgpMimeEncrypted(armoredMessage: string): { contentType: string; body: string } {
  const b = randomBoundary();
  const body = [
    'This is an OpenPGP/MIME encrypted message (RFC 3156)',
    '',
    `--${b}`,
    'Content-Type: application/pgp-encrypted',
    'Content-Description: PGP/MIME version identification',
    '',
    'Version: 1',
    '',
    `--${b}`,
    'Content-Type: application/octet-stream; name="encrypted.asc"',
    'Content-Description: OpenPGP encrypted message',
    'Content-Disposition: inline; filename="encrypted.asc"',
    '',
    armoredMessage.trim(),
    '',
    `--${b}--`,
    '',
  ].join('\r\n');
  return {
    contentType: `multipart/encrypted; protocol="application/pgp-encrypted"; boundary="${b}"`,
    body,
  };
}

/** Extract armored PGP from a multipart/encrypted body or a lone armor blob. */
export function extractPgpArmor(text: string): string | null {
  const m = text.match(/-----BEGIN PGP MESSAGE-----[\s\S]*?-----END PGP MESSAGE-----/);
  return m ? m[0] : null;
}

export function extractClearsigned(text: string): string | null {
  const m = text.match(/-----BEGIN PGP SIGNED MESSAGE-----[\s\S]*?-----END PGP SIGNATURE-----/);
  return m ? m[0] : null;
}
