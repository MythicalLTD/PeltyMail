import { api } from './api';
import { getDesktop, isDesktopApp, saveDesktop } from './desktop';

export type PushState =
  | 'unsupported' // browser has no Web Push
  | 'ios-needs-install' // iPhone/iPad Safari: must "Add to Home Screen" first
  | 'insecure' // not https
  | 'denied'
  | 'off'
  | 'on';

export const isIOS = () =>
  /iphone|ipad|ipod/i.test(navigator.userAgent) ||
  (navigator.platform === 'MacIntel' && navigator.maxTouchPoints > 1);

export const isStandalone = () =>
  window.matchMedia('(display-mode: standalone)').matches || (navigator as any).standalone === true;

export async function registerServiceWorker(): Promise<ServiceWorkerRegistration | null> {
  if (!('serviceWorker' in navigator)) return null;
  try {
    return await navigator.serviceWorker.register('/sw.js', { scope: '/' });
  } catch (e) {
    console.warn('service worker registration failed', e);
    return null;
  }
}

export async function getPushState(): Promise<PushState> {
  if (isDesktopApp) return (await getDesktop()).notifications ? 'on' : 'off';
  if (!window.isSecureContext) return 'insecure';
  const hasPush = 'serviceWorker' in navigator && 'PushManager' in window && 'Notification' in window;
  if (!hasPush) return isIOS() && !isStandalone() ? 'ios-needs-install' : 'unsupported';
  if (Notification.permission === 'denied') return 'denied';
  const reg = await navigator.serviceWorker.getRegistration();
  const sub = await reg?.pushManager.getSubscription();
  return sub && Notification.permission === 'granted' ? 'on' : 'off';
}

function keyToBytes(base64url: string): Uint8Array<ArrayBuffer> {
  const b64 = base64url.replace(/-/g, '+').replace(/_/g, '/');
  const pad = b64.length % 4 ? '='.repeat(4 - (b64.length % 4)) : '';
  const bin = atob(b64 + pad);
  const out = new Uint8Array(new ArrayBuffer(bin.length));
  for (let i = 0; i < bin.length; i++) out[i] = bin.charCodeAt(i);
  return out;
}

function isHelium(): boolean {
  const ua = navigator.userAgent;
  if (/helium/i.test(ua)) return true;
  // Helium often keeps a plain Chromium UA; brands list is the reliable signal.
  const brands = (navigator as Navigator & { userAgentData?: { brands?: { brand: string }[] } }).userAgentData?.brands;
  return !!brands?.some((b) => /helium/i.test(b.brand));
}

const SUBSCRIBE_TIMEOUT = 'PUSH_SUBSCRIBE_TIMEOUT';

function pushErrorMessage(e: unknown): string {
  const msg = e instanceof Error ? e.message : String(e);
  const name = e instanceof DOMException ? e.name : '';
  // keep the browser's own wording visible so failures can actually be diagnosed
  const detail = msg && msg !== SUBSCRIBE_TIMEOUT ? ` (${name ? `${name}: ` : ''}${msg})` : '';
  if (name === 'NotAllowedError' || /not allowed|permission/i.test(msg)) {
    return 'Notifications were not allowed';
  }
  if (msg === SUBSCRIBE_TIMEOUT) {
    return 'The browser’s push service did not answer in time. Check your connection (VPN or firewall can block it) and try again.';
  }
  if (/push service error|retrieving push subscription/i.test(msg) || name === 'AbortError') {
    if (isHelium()) {
      return `Helium blocks or replaces Google push by default. Update to Helium 0.21.3+ (Autopush), or try Chrome / Firefox.${detail}`;
    }
    if (/brave/i.test(navigator.userAgent)) {
      return `In Brave, turn on "Use Google services for push messaging" under Privacy, then try again.${detail}`;
    }
    // Privacy Chromium builds (Helium, ungoogled-chromium…) usually report themselves as
    // "Google Chrome", so they can't be told apart here: don't blame Chrome specifically.
    return `This browser couldn’t register with its push service. Google Chrome, Edge and Firefox do this out of the box; privacy builds of Chromium (Helium, ungoogled-chromium, Brave) often have it switched off.${detail}`;
  }
  return msg || 'Could not enable notifications';
}

function subscribeWithTimeout(reg: ServiceWorkerRegistration, key: string): Promise<PushSubscription> {
  // Some ungoogled Chromium builds hang forever instead of rejecting. Chrome's first
  // registration with its push service can legitimately take a while, so be patient.
  return Promise.race([
    reg.pushManager.subscribe({ userVisibleOnly: true, applicationServerKey: keyToBytes(key) }),
    new Promise<never>((_, reject) => setTimeout(() => reject(new Error(SUBSCRIBE_TIMEOUT)), 45_000)),
  ]);
}

/** Must be called from a user gesture (button click), especially on iOS. */
export async function enablePush(): Promise<void> {
  if (isDesktopApp) {
    await saveDesktop({ notifications: true });
    return;
  }
  try {
    const permission = await Notification.requestPermission();
    if (permission !== 'granted') throw new Error('Notifications were not allowed');
    const reg = (await navigator.serviceWorker.getRegistration()) || (await registerServiceWorker());
    if (!reg) throw new Error('Service worker is not available');
    await navigator.serviceWorker.ready;
    const { public_key } = await api.get<{ public_key: string }>('/push/key');
    let sub = await reg.pushManager.getSubscription();
    if (sub) {
      // re-subscribe if the server key changed
      const current = sub.options.applicationServerKey;
      const same =
        current &&
        btoa(String.fromCharCode(...new Uint8Array(current)))
          .replace(/\+/g, '-')
          .replace(/\//g, '_')
          .replace(/=+$/, '') === public_key;
      if (!same) {
        await sub.unsubscribe();
        sub = null;
      }
    }
    if (!sub) {
      try {
        sub = await subscribeWithTimeout(reg, public_key);
      } catch (e) {
        // A stale registration makes Chrome answer "push service error": drop it, retry once.
        if (!(e instanceof DOMException && e.name === 'AbortError')) throw e;
        await (await reg.pushManager.getSubscription())?.unsubscribe().catch(() => false);
        sub = await subscribeWithTimeout(reg, public_key);
      }
    }
    await api.post('/push/subscribe', sub.toJSON());
  } catch (e) {
    console.warn('[push] enable failed', e);
    throw new Error(pushErrorMessage(e));
  }
}

export async function disablePush(): Promise<void> {
  if (isDesktopApp) {
    await saveDesktop({ notifications: false });
    return;
  }
  const reg = await navigator.serviceWorker.getRegistration();
  const sub = await reg?.pushManager.getSubscription();
  if (sub) {
    await api.post('/push/unsubscribe', { endpoint: sub.endpoint }).catch(() => {});
    await sub.unsubscribe();
  }
}

export async function currentEndpoint(): Promise<string | undefined> {
  if (isDesktopApp) return undefined;
  const reg = await navigator.serviceWorker?.getRegistration();
  const sub = await reg?.pushManager.getSubscription();
  return sub?.endpoint;
}

export function clearBadge() {
  if (isDesktopApp) return; // shows the unread count instead, see useDesktopBadge
  navigator.serviceWorker?.controller?.postMessage({ type: 'clear-badge' });
  (navigator as any).clearAppBadge?.().catch?.(() => {});
}
