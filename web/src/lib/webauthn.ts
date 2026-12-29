// Passkeys: converts between the server's JSON (base64url) and the browser WebAuthn API.
import { isDesktopApp } from './desktop';
import { api, type Me, type PasskeyInfo } from './api';

const b64urlToBuf = (s: string): ArrayBuffer => {
  const b64 = s.replace(/-/g, '+').replace(/_/g, '/');
  const pad = b64.length % 4 ? '='.repeat(4 - (b64.length % 4)) : '';
  const bin = atob(b64 + pad);
  const out = new Uint8Array(bin.length);
  for (let i = 0; i < bin.length; i++) out[i] = bin.charCodeAt(i);
  return out.buffer;
};

const bufToB64url = (buf: ArrayBuffer | null | undefined): string | undefined => {
  if (!buf) return undefined;
  const bytes = new Uint8Array(buf);
  let bin = '';
  for (let i = 0; i < bytes.length; i++) bin += String.fromCharCode(bytes[i]);
  return btoa(bin).replace(/\+/g, '-').replace(/\//g, '_').replace(/=+$/, '');
};

// the desktop window is not on the server's address, where passkeys belong
export const passkeysSupported = () =>
  !isDesktopApp && typeof window !== 'undefined' && !!window.PublicKeyCredential && !!navigator.credentials;

export async function registerPasskey(name?: string): Promise<PasskeyInfo> {
  const { ceremony, options } = await api.post<{ ceremony: string; options: any }>('/passkeys/register/start');
  const pk = options.publicKey;
  pk.challenge = b64urlToBuf(pk.challenge);
  pk.user.id = b64urlToBuf(pk.user.id);
  pk.excludeCredentials = (pk.excludeCredentials || []).map((c: any) => ({ ...c, id: b64urlToBuf(c.id) }));

  const cred = (await navigator.credentials.create({ publicKey: pk })) as PublicKeyCredential | null;
  if (!cred) throw new Error('Passkey creation was cancelled');
  const res = cred.response as AuthenticatorAttestationResponse;

  return api.post<PasskeyInfo>('/passkeys/register/finish', {
    ceremony,
    name,
    credential: {
      id: cred.id,
      rawId: bufToB64url(cred.rawId),
      type: cred.type,
      extensions: cred.getClientExtensionResults(),
      response: {
        attestationObject: bufToB64url(res.attestationObject),
        clientDataJSON: bufToB64url(res.clientDataJSON),
        transports: typeof res.getTransports === 'function' ? res.getTransports() : undefined,
      },
    },
  });
}

export async function loginWithPasskey(): Promise<Me> {
  const { ceremony, options } = await api.post<{ ceremony: string; options: any }>('/passkeys/login/start');
  const pk = options.publicKey;
  pk.challenge = b64urlToBuf(pk.challenge);
  pk.allowCredentials = (pk.allowCredentials || []).map((c: any) => ({ ...c, id: b64urlToBuf(c.id) }));

  const cred = (await navigator.credentials.get({ publicKey: pk })) as PublicKeyCredential | null;
  if (!cred) throw new Error('Sign-in was cancelled');
  const res = cred.response as AuthenticatorAssertionResponse;

  return api.post<Me>('/passkeys/login/finish', {
    ceremony,
    credential: {
      id: cred.id,
      rawId: bufToB64url(cred.rawId),
      type: cred.type,
      extensions: cred.getClientExtensionResults(),
      response: {
        authenticatorData: bufToB64url(res.authenticatorData),
        clientDataJSON: bufToB64url(res.clientDataJSON),
        signature: bufToB64url(res.signature),
        userHandle: bufToB64url(res.userHandle),
      },
    },
  });
}

export function friendlyPasskeyError(e: unknown): string {
  if (e instanceof DOMException) {
    if (e.name === 'NotAllowedError') return 'The passkey prompt was closed or timed out.';
    if (e.name === 'InvalidStateError') return 'This device already has a passkey for your account.';
    if (e.name === 'SecurityError') return 'Passkeys need HTTPS and the correct PELTYMAIL_PUBLIC_URL.';
  }
  return e instanceof Error ? e.message : 'Something went wrong';
}
