//! Encrypted device cache for offline mail (IndexedDB + Web Crypto AES-GCM).
//! Mail still lives on IMAP/JMAP; this is a per-device sealed copy for reading offline.

import { inTab } from './inbox';
import {
  api,
  ApiError,
  type Account,
  type Detail,
  type Folder,
  type Identity,
  type Me,
  type MessagePage,
  type SetupStatus,
} from './api';
import { appServer, isPrivateApp } from './desktop';

const DB_NAME = 'peltymail-offline';
const DB_VERSION = 2;
const PAGE_SIZE = 40;
/** Cap when the user picks “All”: stop earlier via has_more. */
const ALL_PAGES_CAP = 50_000;
const LIMIT_STORAGE_KEY = 'pm-offline-download-limit';
const BOOTSTRAP_KEY = 'bootstrap';

/** How many Inbox messages to seal on this browser. Server mail is always full. */
export type OfflineDownloadLimit = number | 'all';

export const OFFLINE_LIMIT_OPTIONS: { value: OfflineDownloadLimit; label: string }[] = [
  { value: 100, label: '100' },
  { value: 200, label: '200' },
  { value: 500, label: '500' },
  { value: 1_000, label: '1,000' },
  { value: 5_000, label: '5,000' },
  { value: 'all', label: 'All' },
];

export const DEFAULT_OFFLINE_LIMIT: OfflineDownloadLimit = 200;

function parseOfflineLimit(raw: string | null | undefined): OfflineDownloadLimit {
  if (raw == null || raw === '') return DEFAULT_OFFLINE_LIMIT;
  if (raw === 'all') return 'all';
  const n = Number(raw);
  if (!Number.isFinite(n) || n < 1) return DEFAULT_OFFLINE_LIMIT;
  return Math.floor(n);
}

export function getOfflineDownloadLimit(): OfflineDownloadLimit {
  if (typeof localStorage === 'undefined') return DEFAULT_OFFLINE_LIMIT;
  try {
    return parseOfflineLimit(localStorage.getItem(LIMIT_STORAGE_KEY));
  } catch {
    return DEFAULT_OFFLINE_LIMIT;
  }
}

export function setOfflineDownloadLimit(limit: OfflineDownloadLimit): void {
  if (typeof localStorage === 'undefined') return;
  try {
    const value = limit === 'all' ? 'all' : String(Math.floor(limit));
    localStorage.setItem(LIMIT_STORAGE_KEY, value);
    if (isPrivateApp) void withStore('meta', 'readwrite', (s) => s.put(value, LIMIT_STORAGE_KEY)).catch(() => {});
  } catch {
    /* private mode / quota */
  }
}

export function formatOfflineLimit(limit: OfflineDownloadLimit): string {
  if (limit === 'all') return 'all Inbox mail';
  return `~${limit.toLocaleString()} recent messages`;
}

function pagesForLimit(limit: OfflineDownloadLimit): number {
  if (limit === 'all') return ALL_PAGES_CAP;
  return Math.max(1, Math.ceil(limit / PAGE_SIZE));
}

function messageCap(limit: OfflineDownloadLimit): number {
  return limit === 'all' ? Number.POSITIVE_INFINITY : limit;
}

type StoreName = 'crypto' | 'folders' | 'lists' | 'details' | 'meta' | 'outbox';

export type ComposeQueueKind = 'send' | 'draft';

/** Offline compose payload queued until the browser is online again. */
export interface ComposeQueueItem {
  id: string;
  kind: ComposeQueueKind;
  body: unknown;
  createdAt: number;
}

interface SealedBlob {
  iv: string;
  ct: string;
}

/** In place of a key: the app's database is encrypted as a whole. */
const IN_APP = 'app';

interface CryptoRow {
  id: 'device';
  userId: number;
  key: CryptoKey | typeof IN_APP;
}

interface CacheStats {
  details: number;
  lists: number;
  folders: number;
  lastPrefetchAt: number | null;
  lastPrefetchAccount: number | null;
  /** unix ms of last successful inbox prefetch per account id */
  lastByAccount?: Record<string, number>;
}

/** Last-known session snapshot so the app can boot and open cached mail offline. */
export interface BootstrapCache {
  me: Me;
  accounts: Account[];
  identities: Identity[];
  status: SetupStatus;
  at: number;
}

export interface OfflineStatus {
  online: boolean;
  fromCache: boolean;
}

type StatusListener = (s: OfflineStatus) => void;

let dbPromise: Promise<IDBDatabase> | null = null;
let deviceKey: CryptoRow['key'] | null = null;
let boundUserId: number | null = null;
let fromCache = false;
const listeners = new Set<StatusListener>();

function notify() {
  const s = getOfflineStatus();
  listeners.forEach((l) => l(s));
}

export function getOfflineStatus(): OfflineStatus {
  return { online: typeof navigator === 'undefined' ? true : navigator.onLine, fromCache };
}

export function subscribeOfflineStatus(fn: StatusListener): () => void {
  listeners.add(fn);
  fn(getOfflineStatus());
  return () => listeners.delete(fn);
}

export function markServingCache(v: boolean) {
  if (fromCache === v) return;
  fromCache = v;
  notify();
}

if (typeof window !== 'undefined') {
  window.addEventListener('online', () => {
    markServingCache(false);
    notify();
    void flushComposeQueue();
  });
  window.addEventListener('offline', () => notify());
}

export function isOfflineError(e: unknown): boolean {
  if (typeof navigator !== 'undefined' && !navigator.onLine) return true;
  if (e instanceof TypeError) return true;
  if (e instanceof DOMException && (e.name === 'NetworkError' || e.name === 'AbortError')) return true;
  if (e instanceof ApiError) {
    // 0 = network; 408/502/503/504 = gateway/upstream blips: keep serving sealed cache
    if (e.status === 0 || e.status === 408 || e.status === 502 || e.status === 503 || e.status === 504) return true;
  }
  return false;
}

function openDb(): Promise<IDBDatabase> {
  if (dbPromise) return dbPromise;
  dbPromise = new Promise((resolve, reject) => {
    const req = indexedDB.open(DB_NAME, DB_VERSION);
    req.onupgradeneeded = () => {
      const db = req.result;
      for (const name of ['crypto', 'folders', 'lists', 'details', 'meta', 'outbox'] as StoreName[]) {
        if (!db.objectStoreNames.contains(name)) db.createObjectStore(name);
      }
    };
    req.onsuccess = () => resolve(req.result);
    req.onerror = () => reject(req.error ?? new Error('indexedDB open failed'));
  });
  return dbPromise;
}

function idbReq<T>(req: IDBRequest<T>): Promise<T> {
  return new Promise((resolve, reject) => {
    req.onsuccess = () => resolve(req.result);
    req.onerror = () => reject(req.error ?? new Error('indexedDB request failed'));
  });
}

/** The same as an IndexedDB store, but in the database of the desktop app. */
const appStep = async (steps: object[]) => api.post<unknown[]>('/desktop/cache', steps);
const appStore = (store: StoreName) => {
  const one = async (step: object) => (await appStep([{ store, ...step }]))[0] ?? undefined;
  return {
    get: (key: string) => one({ op: 'get', key }),
    put: (value: unknown, key: string) => one({ op: 'put', key, value }),
    delete: (key: string) => one({ op: 'delete', key }),
    clear: () => one({ op: 'clear' }),
    count: () => one({ op: 'count' }),
    getAll: (r?: IDBKeyRange) => one({ op: 'values', from: r?.lower, to: r?.upper }),
    getAllKeys: (r?: IDBKeyRange) => one({ op: 'keys', from: r?.lower, to: r?.upper }),
  } as unknown as IDBObjectStore;
};

async function withStore<T>(store: StoreName, mode: IDBTransactionMode, fn: (s: IDBObjectStore) => IDBRequest<T> | Promise<T>): Promise<T> {
  if (isPrivateApp) return (await fn(appStore(store))) as T;
  const db = await openDb();
  const tx = db.transaction(store, mode);
  const s = tx.objectStore(store);
  const out = fn(s);
  const value = out instanceof IDBRequest ? await idbReq(out) : await out;
  await new Promise<void>((resolve, reject) => {
    tx.oncomplete = () => resolve();
    tx.onerror = () => reject(tx.error ?? new Error('transaction failed'));
    tx.onabort = () => reject(tx.error ?? new Error('transaction aborted'));
  });
  return value;
}

function b64(buf: ArrayBuffer | Uint8Array): string {
  const u8 = buf instanceof Uint8Array ? buf : new Uint8Array(buf);
  let s = '';
  for (let i = 0; i < u8.length; i++) s += String.fromCharCode(u8[i]!);
  return btoa(s);
}

function fromB64(s: string): Uint8Array {
  const bin = atob(s);
  const out = new Uint8Array(bin.length);
  for (let i = 0; i < bin.length; i++) out[i] = bin.charCodeAt(i);
  return out;
}

async function generateKey(): Promise<CryptoRow['key']> {
  if (isPrivateApp) return IN_APP;
  return crypto.subtle.generateKey({ name: 'AES-GCM', length: 256 }, false, ['encrypt', 'decrypt']);
}

/** Bind / load the device key for this user. Call after login when `me.id` is known. */
export async function ensureOfflineUser(userId: number): Promise<void> {
  if (boundUserId === userId && deviceKey) return;
  const row = await withStore<CryptoRow | undefined>('crypto', 'readonly', (s) => s.get('device'));
  if (row && row.userId === userId && row.key) {
    if (isPrivateApp) {
      const limit = await withStore<string | undefined>('meta', 'readonly', (s) => s.get(LIMIT_STORAGE_KEY));
      if (limit) localStorage.setItem(LIMIT_STORAGE_KEY, limit);
    }
    deviceKey = row.key;
    boundUserId = userId;
    return;
  }
  // different user or first run: wipe sealed mail for the previous key
  if (row && row.userId !== userId) {
    await clearOfflineStores();
  }
  const key = await generateKey();
  await withStore('crypto', 'readwrite', (s) => s.put({ id: 'device', userId, key } satisfies CryptoRow, 'device'));
  deviceKey = key;
  boundUserId = userId;
}

async function getKey(): Promise<CryptoRow['key']> {
  if (deviceKey) return deviceKey;
  const row = await withStore<CryptoRow | undefined>('crypto', 'readonly', (s) => s.get('device'));
  if (!row?.key) throw new Error('offline cache not initialized');
  deviceKey = row.key;
  boundUserId = row.userId;
  return deviceKey;
}

function asBufferSource(u8: Uint8Array): BufferSource {
  return u8 as unknown as BufferSource;
}

async function seal(value: unknown): Promise<SealedBlob> {
  const key = await getKey();
  if (key === IN_APP) return { iv: IN_APP, ct: JSON.stringify(value) };
  const iv = crypto.getRandomValues(new Uint8Array(12));
  const plain = new TextEncoder().encode(JSON.stringify(value));
  const ct = await crypto.subtle.encrypt({ name: 'AES-GCM', iv: asBufferSource(iv) }, key, asBufferSource(plain));
  return { iv: b64(iv), ct: b64(ct) };
}

async function openSealed<T>(blob: SealedBlob | undefined | null): Promise<T | null> {
  if (!blob?.iv || !blob?.ct) return null;
  try {
    const key = await getKey();
    if (key === IN_APP) return JSON.parse(blob.ct) as T;
    const iv = fromB64(blob.iv);
    const ct = fromB64(blob.ct);
    const plain = await crypto.subtle.decrypt({ name: 'AES-GCM', iv: asBufferSource(iv) }, key, asBufferSource(ct));
    return JSON.parse(new TextDecoder().decode(plain)) as T;
  } catch {
    return null;
  }
}

export interface LocalDirectory {
  user_id: number;
  account_id: number;
  entries: [string, string][];
  at: number;
}

export async function putDirectory(userId: number, accountId: number, dir: LocalDirectory) {
  await getKey();
  if (boundUserId !== userId || dir.user_id !== userId || dir.account_id !== accountId) throw new Error('Mailbox or session changed; refresh again.');
  const sealed = await seal(dir);
  if (boundUserId !== userId) throw new Error('Session changed');
  await withStore('meta', 'readwrite', s => s.put(sealed, `oab:${userId}:${accountId}`));
}

export async function getDirectory(userId: number, accountId: number) {
  const blob = await withStore<SealedBlob | undefined>('meta', 'readonly', s => s.get(`oab:${userId}:${accountId}`));
  const dir = await openSealed<LocalDirectory>(blob);
  return boundUserId === userId && dir?.user_id === userId && dir.account_id === accountId ? dir : null;
}

function filterKey(filters: object | undefined): string {
  if (!filters) return '';
  const entries = Object.entries(filters as Record<string, unknown>)
    .filter(([, v]) => v !== undefined && v !== '' && v !== false)
    .sort(([a], [b]) => a.localeCompare(b));
  return JSON.stringify(entries);
}

let bootstrapWrite: Promise<void> = Promise.resolve();

/** Save/merge the signed-in session so a cold start offline can still open the app. */
export async function putBootstrap(patch: Partial<Omit<BootstrapCache, 'at'>> & { me?: Me }): Promise<void> {
  bootstrapWrite = bootstrapWrite
    .catch(() => {})
    .then(async () => {
      try {
        await getKey();
        const prev = (await getBootstrap()) ?? null;
        if (!patch.me && !prev?.me) return;
        const next: BootstrapCache = {
          me: patch.me ?? prev!.me,
          accounts: patch.accounts ?? prev?.accounts ?? [],
          identities: patch.identities ?? prev?.identities ?? [],
          status: patch.status ??
            prev?.status ?? {
              needs_setup: false,
              allow_registration: false,
              app_name: 'PeltyMail',
              short_name: 'PeltyMail',
              description: 'Your self-hosted inbox for every address.',
              accent: '#0a84ff',
              assets: { logo_light: null, logo_dark: null, favicon: null, icon: null },
              secure_context: true,
              version: '',
            },
          at: Date.now(),
        };
        const sealed = await seal(next);
        await withStore('meta', 'readwrite', (s) => s.put(sealed, BOOTSTRAP_KEY));
      } catch {
        /* ignore quota / crypto failures */
      }
    });
  await bootstrapWrite;
}

export async function getBootstrap(): Promise<BootstrapCache | null> {
  try {
    const sealed = await withStore<SealedBlob | undefined>('meta', 'readonly', (s) => s.get(BOOTSTRAP_KEY));
    return openSealed<BootstrapCache>(sealed);
  } catch {
    return null;
  }
}

export async function putFolders(accountId: number, folders: Folder[]): Promise<void> {
  try {
    const sealed = await seal({ folders, at: Date.now() });
    await withStore('folders', 'readwrite', (s) => s.put(sealed, String(accountId)));
    await bumpStats('folders');
  } catch {
    /* ignore quota / crypto failures */
  }
}

export async function getFolders(accountId: number): Promise<Folder[] | null> {
  try {
    const sealed = await withStore<SealedBlob | undefined>('folders', 'readonly', (s) => s.get(String(accountId)));
    const data = await openSealed<{ folders: Folder[] }>(sealed);
    return data?.folders ?? null;
  } catch {
    return null;
  }
}

export async function putListPage(
  accountId: number,
  folder: string,
  filters: object | undefined,
  page: MessagePage,
): Promise<void> {
  try {
    const key = `${accountId}|${folder}|${filterKey(filters)}|${page.page}`;
    const sealed = await seal(page);
    await withStore('lists', 'readwrite', (s) => s.put(sealed, key));
    // also index summaries into details store lightly? skip: details come from open/prefetch
    await bumpStats('lists');
  } catch {
    /* ignore */
  }
}

export async function getListPage(
  accountId: number,
  folder: string,
  filters: object | undefined,
  page: number,
): Promise<MessagePage | null> {
  try {
    const key = `${accountId}|${folder}|${filterKey(filters)}|${page}`;
    const sealed = await withStore<SealedBlob | undefined>('lists', 'readonly', (s) => s.get(key));
    const saved = await openSealed<MessagePage>(sealed);
    const { category, ...rest } = (filters ?? {}) as { category?: string };
    if (saved || !category) return saved;
    // a tab that was never open: take its mail from the saved copy of the whole folder
    const all = await getListPage(accountId, folder, rest, page);
    return all && { ...all, partial: true, messages: inTab(all.messages, category) };
  } catch {
    return null;
  }
}

export async function putDetail(accountId: number, folder: string, detail: Detail): Promise<void> {
  try {
    const key = `${accountId}|${folder}|${detail.uid}`;
    if (detail.smime?.encrypted) {
      // decrypted here, so it does not stay on the device; only that there is nothing to download
      await withStore('details', 'readwrite', (s) => s.put({ iv: '', ct: '' } satisfies SealedBlob, key));
      return;
    }
    const sealed = await seal(detail);
    await withStore('details', 'readwrite', (s) => s.put(sealed, key));
    await bumpStats('details');
  } catch {
    /* ignore */
  }
}

export async function getDetail(accountId: number, folder: string, uid: number): Promise<Detail | null> {
  try {
    const key = `${accountId}|${folder}|${uid}`;
    const sealed = await withStore<SealedBlob | undefined>('details', 'readonly', (s) => s.get(key));
    return openSealed<Detail>(sealed);
  } catch {
    return null;
  }
}

async function bumpStats(kind: 'folders' | 'lists' | 'details'): Promise<void> {
  const stats = (await getStats()) ?? emptyStats();
  // recount cheaply by scanning keys would be slow; approximate with increments on put is fine for UI
  if (kind === 'folders') stats.folders += 1;
  if (kind === 'lists') stats.lists += 1;
  if (kind === 'details') stats.details += 1;
  await withStore('meta', 'readwrite', (s) => s.put(stats, 'stats'));
}

function emptyStats(): CacheStats {
  return { details: 0, lists: 0, folders: 0, lastPrefetchAt: null, lastPrefetchAccount: null, lastByAccount: {} };
}

const AUTO_COOLDOWN_MS = 30 * 60 * 1000;
let autoPrefetchBusy = false;

async function rememberPrefetch(accountId: number): Promise<void> {
  const stats = (await getStats()) ?? emptyStats();
  const counted = await countCached();
  stats.details = counted.details;
  stats.lists = counted.lists;
  stats.folders = counted.folders;
  stats.lastPrefetchAt = Date.now();
  stats.lastPrefetchAccount = accountId;
  stats.lastByAccount = { ...(stats.lastByAccount ?? {}), [String(accountId)]: Date.now() };
  await withStore('meta', 'readwrite', (s) => s.put(stats, 'stats'));
}

/**
 * Background: download Inbox for each account if due (amount = user Offline setting).
 * Skips when offline, already running, or prefetched within the cooldown.
 */
export async function autoPrefetchAccounts(
  accountIds: number[],
  opts?: { force?: boolean; /** light refresh after new mail */ pages?: number; limit?: OfflineDownloadLimit },
): Promise<void> {
  if (typeof navigator !== 'undefined' && !navigator.onLine) return;
  if (autoPrefetchBusy || accountIds.length === 0) return;
  autoPrefetchBusy = true;
  try {
    await getKey().catch(() => null);
    if (!deviceKey) return;
    const stats = (await getStats()) ?? emptyStats();
    const by = stats.lastByAccount ?? {};
    const now = Date.now();
    const limit = opts?.limit ?? getOfflineDownloadLimit();
    for (const id of accountIds) {
      if (!opts?.force) {
        const last = by[String(id)] ?? 0;
        if (now - last < AUTO_COOLDOWN_MS) continue;
      }
      try {
        await prefetchInbox(id, opts?.pages != null ? { pages: opts.pages } : { limit });
      } catch {
        /* keep going for other accounts */
      }
    }
  } finally {
    autoPrefetchBusy = false;
  }
}

export async function getStats(): Promise<CacheStats | null> {
  try {
    return (await withStore<CacheStats | undefined>('meta', 'readonly', (s) => s.get('stats'))) ?? emptyStats();
  } catch {
    return null;
  }
}

/** Accurate counts for Settings (scans key counts). */
export async function countCached(): Promise<{ details: number; lists: number; folders: number }> {
  const count = (name: StoreName) => withStore<number>(name, 'readonly', (s) => s.count());
  const [details, lists, folders] = await Promise.all([count('details'), count('lists'), count('folders')]);
  return { details, lists, folders };
}

async function clearOfflineStores(): Promise<void> {
  await Promise.all((['folders', 'lists', 'details', 'meta', 'outbox'] as StoreName[]).map((name) => withStore(name, 'readwrite', (s) => s.clear())));
}

/** Queue a send or draft while offline; flushed on reconnect. */
export async function enqueueCompose(kind: ComposeQueueKind, body: unknown): Promise<ComposeQueueItem> {
  const item: ComposeQueueItem = {
    id: `${Date.now()}-${Math.random().toString(36).slice(2, 10)}`,
    kind,
    body,
    createdAt: Date.now(),
  };
  await withStore('outbox', 'readwrite', (s) => s.put(item, item.id));
  notifyOutbox();
  return item;
}

export async function listComposeQueue(): Promise<ComposeQueueItem[]> {
  const rows = await withStore<ComposeQueueItem[]>('outbox', 'readonly', (s) => s.getAll());
  return (rows ?? []).sort((a, b) => a.createdAt - b.createdAt);
}

export async function composeQueueCount(): Promise<number> {
  return withStore('outbox', 'readonly', (s) => s.count());
}

async function removeComposeItem(id: string): Promise<void> {
  await withStore('outbox', 'readwrite', (s) => s.delete(id));
}

let outboxFlushBusy = false;
const outboxListeners = new Set<() => void>();
let outboxActivity: { done: number; total: number; label?: string } | null = null;

function notifyOutbox() {
  outboxListeners.forEach((fn) => fn());
}

export function getOutboxActivity(): { done: number; total: number; label?: string } | null {
  return outboxActivity;
}

export function subscribeOutboxActivity(fn: () => void): () => void {
  outboxListeners.add(fn);
  return () => {
    outboxListeners.delete(fn);
  };
}

/** Drive SyncStatus for sequential sends (mail merge, etc.). */
export function setBatchSendActivity(a: { done: number; total: number; label?: string } | null) {
  outboxActivity = a;
  notifyOutbox();
}

function composeOnline(): boolean {
  return typeof navigator === 'undefined' || navigator.onLine;
}

/** POST queued send/draft payloads once the network is back. */
export async function flushComposeQueue(): Promise<{ sent: number; drafts: number }> {
  if (outboxFlushBusy || !composeOnline()) return { sent: 0, drafts: 0 };
  const items = await listComposeQueue();
  if (!items.length) return { sent: 0, drafts: 0 };
  outboxFlushBusy = true;
  let sent = 0;
  let drafts = 0;
  outboxActivity = { done: 0, total: items.length };
  notifyOutbox();
  try {
    for (let i = 0; i < items.length; i++) {
      if (!composeOnline()) break;
      const item = items[i]!;
      try {
        if (item.kind === 'send') {
          await api.post('/send', item.body);
          sent += 1;
        } else {
          await api.post('/drafts', item.body);
          drafts += 1;
        }
        await removeComposeItem(item.id);
      } catch (e) {
        if (isOfflineError(e)) break;
        // Drop permanently bad payloads so one poison item cannot block the queue.
        await removeComposeItem(item.id);
      }
      outboxActivity = { done: i + 1, total: items.length };
      notifyOutbox();
    }
  } finally {
    outboxFlushBusy = false;
    outboxActivity = null;
    notifyOutbox();
  }
  return { sent, drafts };
}

// Notes live next to the mail, one sealed record each. Sorted keys make "all notes" one range.
// The desktop app shows this computer and a server on the same address, so each has its own.
const PLACE = appServer ?? '';
const NOTE = `note:${PLACE}:`;
const NOTES_STATE = `notes-state:${PLACE}`;
const allNotes = () => IDBKeyRange.bound(NOTE, `${NOTE}\uffff`);

export async function loadNotes<T>(): Promise<{ notes: T[]; state: { seq: number; files: unknown[]; can_publish: boolean } | null }> {
  const blobs = await withStore<SealedBlob[]>('meta', 'readonly', (s) => s.getAll(allNotes()));
  const state = await withStore<SealedBlob | undefined>('meta', 'readonly', (s) => s.get(NOTES_STATE));
  const notes = await Promise.all(blobs.map((b) => openSealed<T>(b)));
  return { notes: notes.filter((n) => n !== null) as T[], state: await openSealed(state) };
}

/** `null` deletes a note. */
export async function storeNotes(list: [string, unknown][], state?: unknown): Promise<void> {
  const sealed = await Promise.all(list.map(async ([k, v]) => [k, v === null ? null : await seal(v)] as const));
  const head = state === undefined ? null : await seal(state);
  if (isPrivateApp) {
    const steps = sealed.map(([k, value]) => (value ? { op: 'put', store: 'meta', key: NOTE + k, value } : { op: 'delete', store: 'meta', key: NOTE + k }));
    if (head) steps.push({ op: 'put', store: 'meta', key: NOTES_STATE, value: head });
    if (steps.length) await appStep(steps);
    return;
  }
  const db = await openDb();
  await new Promise<void>((resolve, reject) => {
    const tx = db.transaction('meta', 'readwrite');
    const s = tx.objectStore('meta');
    for (const [k, v] of sealed) v ? s.put(v, NOTE + k) : s.delete(NOTE + k);
    if (head) s.put(head, NOTES_STATE);
    tx.oncomplete = () => resolve();
    tx.onerror = () => reject(tx.error);
    tx.onabort = () => reject(tx.error);
  });
}

/** Wipe the entire offline DB (logout / clear cache). */
export async function clearOffline(): Promise<void> {
  deviceKey = null;
  boundUserId = null;
  markServingCache(false);
  if (isPrivateApp) {
    await clearOfflineStores();
    await withStore('crypto', 'readwrite', (s) => s.clear());
    return;
  }
  if (dbPromise) {
    try {
      const db = await dbPromise;
      db.close();
    } catch {
      /* ignore */
    }
    dbPromise = null;
  }
  await new Promise<void>((resolve, reject) => {
    const req = indexedDB.deleteDatabase(DB_NAME);
    req.onsuccess = () => resolve();
    req.onerror = () => reject(req.error ?? new Error('deleteDatabase failed'));
    req.onblocked = () => resolve();
  });
}

function poolMap<T, R>(items: T[], limit: number, fn: (item: T, i: number) => Promise<R>): Promise<R[]> {
  const out: R[] = new Array(items.length);
  let next = 0;
  async function worker() {
    while (next < items.length) {
      const i = next++;
      out[i] = await fn(items[i]!, i);
    }
  }
  const n = Math.min(limit, Math.max(1, items.length));
  return Promise.all(Array.from({ length: n }, () => worker())).then(() => out);
}

export interface PrefetchProgress {
  phase: 'lists' | 'bodies';
  done: number;
  total: number;
}

/** App-wide view of the download in progress (status bar), or null when idle. */
export interface SyncActivity extends PrefetchProgress {
  accountId: number;
}

let syncActivity: SyncActivity | null = null;
const syncListeners = new Set<() => void>();

function setSyncActivity(a: SyncActivity | null) {
  syncActivity = a;
  syncListeners.forEach((fn) => fn());
}

export function getSyncActivity(): SyncActivity | null {
  return syncActivity;
}

export function subscribeSyncActivity(fn: () => void): () => void {
  syncListeners.add(fn);
  return () => {
    syncListeners.delete(fn);
  };
}

function networkUp(): boolean {
  return typeof navigator === 'undefined' || navigator.onLine;
}

export interface PrefetchOpts {
  /** Max Inbox messages to cache; `'all'` keeps paging until the folder ends. */
  limit?: OfflineDownloadLimit;
  /** Explicit page count (used for light new-mail refresh). Overrides limit when set. */
  pages?: number;
  onProgress?: (p: PrefetchProgress) => void;
}

/** Download INBOX list pages + message bodies for offline reading on this browser. */
export async function prefetchInbox(
  accountId: number,
  opts: PrefetchOpts | number = {},
  onProgress?: (p: PrefetchProgress) => void,
): Promise<{ messages: number; bodies: number }> {
  // legacy: prefetchInbox(id, pages, onProgress)
  const normalized: PrefetchOpts =
    typeof opts === 'number' ? { pages: opts, onProgress } : { ...opts, onProgress: opts.onProgress ?? onProgress };
  const limit = normalized.limit ?? getOfflineDownloadLimit();
  const pages = normalized.pages ?? pagesForLimit(limit);
  const cap = normalized.pages != null ? pages * PAGE_SIZE : messageCap(limit);
  const progressCb = normalized.onProgress;

  let first = false;
  const report = (p: PrefetchProgress) => {
    // looking for new mail is not worth mentioning
    if (first || (p.phase === 'bodies' && p.total > 0)) setSyncActivity({ accountId, ...p });
    progressCb?.(p);
  };
  try {
    if (!networkUp()) return { messages: 0, bodies: 0 };
    await getKey();
    first = !(await getFolders(accountId));
    let folderPath = 'INBOX';
    report({ phase: 'lists', done: 0, total: Number.isFinite(cap) ? Math.ceil(cap / PAGE_SIZE) : pages });
    try {
      const { folders } = await api.get<{ folders: Folder[] }>(`/accounts/${accountId}/folders`);
      await putFolders(accountId, folders);
      const inbox = folders.find((f) => f.special === 'inbox') || folders.find((f) => f.path.toUpperCase() === 'INBOX');
      if (inbox) folderPath = inbox.path;
    } catch (e) {
      if (!isOfflineError(e)) throw e;
      const cached = await getFolders(accountId);
      if (!cached) throw e;
    }

    const uids: number[] = [];
    let listTotalPages = pages;
    for (let page = 0; page < pages; page++) {
      if (!networkUp() || uids.length >= cap) break;
      report({ phase: 'lists', done: page, total: listTotalPages });
      try {
        const p = new URLSearchParams({ folder: folderPath, page: String(page), page_size: String(PAGE_SIZE), threads: 'true' });
        const list = await api.get<MessagePage>(`/accounts/${accountId}/messages?${p}`);
        await putListPage(accountId, folderPath, {}, list);
        if (limit === 'all' && list.total > 0) {
          listTotalPages = Math.max(1, Math.ceil(list.total / PAGE_SIZE));
        }
        for (const m of list.messages) {
          if (uids.length >= cap) break;
          uids.push(m.uid);
        }
        if (!list.has_more || uids.length >= cap) break;
      } catch (e) {
        if (isOfflineError(e)) break;
        throw e;
      }
    }

    // count finished downloads (3 run in parallel, so the start index would jump around)
    const mine = `${accountId}|${folderPath}|`;
    const saved = new Set((await withStore<IDBValidKey[]>('details', 'readonly', (s) => s.getAllKeys(IDBKeyRange.bound(mine, `${mine}\uffff`)))) as string[]);
    const missing = uids.filter((uid) => !saved.has(mine + uid));
    let bodies = uids.length - missing.length;
    let finished = 0;
    let stopBodies = false;
    report({ phase: 'bodies', done: 0, total: missing.length });
    await poolMap(missing, 3, async (uid) => {
      if (stopBodies || !networkUp()) {
        stopBodies = true;
        finished += 1;
        report({ phase: 'bodies', done: finished, total: missing.length });
        return;
      }
      try {
        // saving a copy is not reading it
        const detail = await api.get<Detail>(`/accounts/${accountId}/messages/${uid}?folder=${encodeURIComponent(folderPath)}&mark_seen=false`);
        await putDetail(accountId, folderPath, detail);
        bodies += 1;
      } catch (e) {
        if (isOfflineError(e)) stopBodies = true;
        /* skip single failures */
      }
      finished += 1;
      report({ phase: 'bodies', done: finished, total: missing.length });
    });

    // only mark success when we finished online: an interrupted run should retry later
    if (!stopBodies && networkUp()) await rememberPrefetch(accountId);

    return { messages: uids.length, bodies };
  } finally {
    setSyncActivity(null);
  }
}
