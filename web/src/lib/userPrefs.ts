//! Per-user UI preferences that live on the server (so every device gets them), with a
//! localStorage copy used only as an instant cache for the first paint.

import { api, type Prefs } from './api';

function offlineNow(e?: unknown): boolean {
  if (typeof navigator !== 'undefined' && !navigator.onLine) return true;
  if (e instanceof TypeError) return true;
  if (e instanceof DOMException && (e.name === 'NetworkError' || e.name === 'AbortError')) return true;
  return false;
}

export const LOCAL = {
  sidebarWidth: 'pm-sidebar-width',
  collapsed: 'pm-account-collapsed',
  lastAccount: 'pm-last-account',
  promoDismissed: 'pm-promo-dismissed',
  pushSidebarDismissed: 'pm-push-sidebar-dismissed',
} as const;

/** Set once this browser's old local-only settings have been copied to the server. */
const SYNCED = 'pm-prefs-synced-v1';
const PENDING = 'pm-prefs-pending';

export const DISMISS = { promo: 'promo', pushSidebar: 'push-sidebar' } as const;

function read(key: string): string | null {
  try {
    return localStorage.getItem(key);
  } catch {
    return null;
  }
}

export function writeLocal(key: string, value: string | null) {
  try {
    if (value === null) localStorage.removeItem(key);
    else localStorage.setItem(key, value);
  } catch {
    /* storage unavailable: the server copy still holds it */
  }
}

/** True once server values should win over this browser's local copy. */
export function prefsSynced(): boolean {
  return read(SYNCED) === '1';
}

export function markPrefsSynced() {
  writeLocal(SYNCED, '1');
}

function readPending(): Partial<Prefs> {
  try {
    return JSON.parse(read(PENDING) || '{}') as Partial<Prefs>;
  } catch {
    return {};
  }
}

function writePending(patch: Partial<Prefs> | null) {
  if (!patch || Object.keys(patch).length === 0) writeLocal(PENDING, null);
  else writeLocal(PENDING, JSON.stringify(patch));
}

/** Merge any unsynced offline edits into a prefs object from the server/cache. */
export function applyPendingPrefs<T extends Prefs | Partial<Prefs>>(prefs: T): T {
  const pending = readPending();
  if (!Object.keys(pending).length) return prefs;
  return { ...prefs, ...pending };
}

/** Remember a prefs patch to upload when the network is back. */
export function queuePrefsPatch(patch: Partial<Prefs>) {
  writePending({ ...readPending(), ...patch });
}

let flushBusy = false;

/** Upload queued offline prefs edits. Safe to call often. */
export async function flushPendingPrefs(): Promise<Prefs | null> {
  const pending = readPending();
  if (!Object.keys(pending).length || flushBusy) return null;
  if (typeof navigator !== 'undefined' && !navigator.onLine) return null;
  flushBusy = true;
  try {
    const next = await api.put<Prefs>('/prefs', pending);
    writePending(null);
    cachePrefsLocally(next);
    return next;
  } catch {
    /* keep the queue; retry on the next online event */
    return null;
  } finally {
    flushBusy = false;
  }
}

if (typeof window !== 'undefined') {
  window.addEventListener('online', () => {
    void flushPendingPrefs();
  });
}

/** Settings this browser kept locally before they moved to the server (one-time upload). */
export function collectLocalPrefs(theme: 'dark' | 'light' | 'auto'): Partial<Prefs> {
  const patch: Partial<Prefs> = { theme };
  const w = Number(read(LOCAL.sidebarWidth));
  if (w) patch.sidebar_width = Math.round(w);
  try {
    const map = JSON.parse(read(LOCAL.collapsed) || '{}') as Record<string, boolean>;
    const ids = Object.keys(map).filter((k) => map[k]).map(Number).filter(Boolean);
    if (ids.length) patch.collapsed_accounts = ids;
  } catch {
    /* ignore a broken cache */
  }
  const last = Number(read(LOCAL.lastAccount));
  if (last) patch.last_account = last;
  const dismissed: string[] = [];
  if (read(LOCAL.promoDismissed) === '1') dismissed.push(DISMISS.promo);
  if (read(LOCAL.pushSidebarDismissed) === '1') dismissed.push(DISMISS.pushSidebar);
  if (dismissed.length) patch.dismissed = dismissed;
  return patch;
}

/** Mirrors server prefs into the local cache so the next cold start paints them right away. */
export function cachePrefsLocally(p: Prefs) {
  writeLocal(LOCAL.sidebarWidth, String(p.sidebar_width));
  writeLocal(LOCAL.collapsed, JSON.stringify(Object.fromEntries(p.collapsed_accounts.map((id) => [String(id), true]))));
  if (p.last_account) writeLocal(LOCAL.lastAccount, String(p.last_account));
  writeLocal(LOCAL.promoDismissed, p.dismissed.includes(DISMISS.promo) ? '1' : null);
  writeLocal(LOCAL.pushSidebarDismissed, p.dismissed.includes(DISMISS.pushSidebar) ? '1' : null);
}

/** Fire-and-forget save for code outside React (e.g. remembering the open account). */
export async function putPrefs(patch: Partial<Prefs>): Promise<Prefs | null> {
  try {
    const next = await api.put<Prefs>('/prefs', patch);
    cachePrefsLocally(next);
    return next;
  } catch (e) {
    if (offlineNow(e)) queuePrefsPatch(patch);
    return null;
  }
}
