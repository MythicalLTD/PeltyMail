//! Encrypted device cache for offline mail (IndexedDB + Web Crypto AES-GCM).
//! Mail still lives on IMAP/JMAP; this is a per-device sealed copy for reading offline.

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

const DB_NAME = 'peltymail-offline';
const DB_VERSION = 1;
const PAGE_SIZE = 40;
const DEFAULT_PAGES = 5; // ~200 messages
const BOOTSTRAP_KEY = 'bootstrap';

type StoreName = 'crypto' | 'folders' | 'lists' | 'details' | 'meta';

interface SealedBlob {
  iv: string;
  ct: string;
}

interface CryptoRow {
  id: 'device';
  userId: number;
  key: CryptoKey;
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
let deviceKey: CryptoKey | null = null;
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
  });
  window.addEventListener('offline', () => notify());
}

export function isOfflineError(e: unknown): boolean {
  if (typeof navigator !== 'undefined' && !navigator.onLine) return true;
  if (e instanceof TypeError) return true;
  if (e instanceof DOMException && (e.name === 'NetworkError' || e.name === 'AbortError')) return true;
  if (e instanceof ApiError && e.status === 0) return true;
  return false;
}

function openDb(): Promise<IDBDatabase> {
  if (dbPromise) return dbPromise;
  dbPromise = new Promise((resolve, reject) => {
    const req = indexedDB.open(DB_NAME, DB_VERSION);
    req.onupgradeneeded = () => {
      const db = req.result;
      for (const name of ['crypto', 'folders', 'lists', 'details', 'meta'] as StoreName[]) {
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

async function withStore<T>(store: StoreName, mode: IDBTransactionMode, fn: (s: IDBObjectStore) => IDBRequest<T> | Promise<T>): Promise<T> {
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

async function generateKey(): Promise<CryptoKey> {
  return crypto.subtle.generateKey({ name: 'AES-GCM', length: 256 }, false, ['encrypt', 'decrypt']);
}

/** Bind / load the device key for this user. Call after login when `me.id` is known. */
export async function ensureOfflineUser(userId: number): Promise<void> {
  if (boundUserId === userId && deviceKey) return;
  const row = await withStore<CryptoRow | undefined>('crypto', 'readonly', (s) => s.get('device'));
  if (row && row.userId === userId && row.key) {
    deviceKey = row.key;
    boundUserId = userId;
    return;
  }
  // different user or first run — wipe sealed mail for the previous key
  if (row && row.userId !== userId) {
    await clearOfflineStores();
  }
  const key = await generateKey();
  await withStore('crypto', 'readwrite', (s) => s.put({ id: 'device', userId, key } satisfies CryptoRow, 'device'));
  deviceKey = key;
  boundUserId = userId;
}

async function getKey(): Promise<CryptoKey> {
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
  const iv = crypto.getRandomValues(new Uint8Array(12));
  const plain = new TextEncoder().encode(JSON.stringify(value));
  const ct = await crypto.subtle.encrypt({ name: 'AES-GCM', iv: asBufferSource(iv) }, key, asBufferSource(plain));
  return { iv: b64(iv), ct: b64(ct) };
}

async function openSealed<T>(blob: SealedBlob | undefined | null): Promise<T | null> {
  if (!blob?.iv || !blob?.ct) return null;
  try {
    const key = await getKey();
    const iv = fromB64(blob.iv);
    const ct = fromB64(blob.ct);
    const plain = await crypto.subtle.decrypt({ name: 'AES-GCM', iv: asBufferSource(iv) }, key, asBufferSource(ct));
    return JSON.parse(new TextDecoder().decode(plain)) as T;
  } catch {
    return null;
  }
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
    // also index summaries into details store lightly? skip — details come from open/prefetch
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
    return openSealed<MessagePage>(sealed);
  } catch {
    return null;
  }
}

export async function putDetail(accountId: number, folder: string, detail: Detail): Promise<void> {
  try {
    const key = `${accountId}|${folder}|${detail.uid}`;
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
const AUTO_PAGES = DEFAULT_PAGES;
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
 * Background: download recent Inbox for each account if due.
 * Skips when offline, already running, or prefetched within the cooldown.
 */
export async function autoPrefetchAccounts(accountIds: number[], opts?: { force?: boolean; pages?: number }): Promise<void> {
  if (typeof navigator !== 'undefined' && !navigator.onLine) return;
  if (autoPrefetchBusy || accountIds.length === 0) return;
  autoPrefetchBusy = true;
  try {
    await getKey().catch(() => null);
    if (!deviceKey) return;
    const stats = (await getStats()) ?? emptyStats();
    const by = stats.lastByAccount ?? {};
    const now = Date.now();
    const pages = opts?.pages ?? AUTO_PAGES;
    for (const id of accountIds) {
      if (!opts?.force) {
        const last = by[String(id)] ?? 0;
        if (now - last < AUTO_COOLDOWN_MS) continue;
      }
      try {
        await prefetchInbox(id, pages);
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
  const db = await openDb();
  const count = (name: StoreName) =>
    new Promise<number>((resolve, reject) => {
      const tx = db.transaction(name, 'readonly');
      const req = tx.objectStore(name).count();
      req.onsuccess = () => resolve(req.result);
      req.onerror = () => reject(req.error);
    });
  const [details, lists, folders] = await Promise.all([count('details'), count('lists'), count('folders')]);
  return { details, lists, folders };
}

async function clearOfflineStores(): Promise<void> {
  const db = await openDb();
  await Promise.all(
    (['folders', 'lists', 'details', 'meta'] as StoreName[]).map(
      (name) =>
        new Promise<void>((resolve, reject) => {
          const tx = db.transaction(name, 'readwrite');
          tx.objectStore(name).clear();
          tx.oncomplete = () => resolve();
          tx.onerror = () => reject(tx.error);
        }),
    ),
  );
}

/** Wipe the entire offline DB (logout / clear cache). */
export async function clearOffline(): Promise<void> {
  deviceKey = null;
  boundUserId = null;
  markServingCache(false);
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

/** Download recent INBOX pages + message bodies for offline reading. */
export async function prefetchInbox(
  accountId: number,
  pages = DEFAULT_PAGES,
  onProgress?: (p: PrefetchProgress) => void,
): Promise<{ messages: number; bodies: number }> {
  const report = (p: PrefetchProgress) => {
    setSyncActivity({ accountId, ...p });
    onProgress?.(p);
  };
  try {
    if (!networkUp()) return { messages: 0, bodies: 0 };
    await getKey();
    let folderPath = 'INBOX';
    report({ phase: 'lists', done: 0, total: pages });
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
    for (let page = 0; page < pages; page++) {
      if (!networkUp()) break;
      report({ phase: 'lists', done: page, total: pages });
      try {
        const p = new URLSearchParams({ folder: folderPath, page: String(page), page_size: String(PAGE_SIZE), threads: 'true' });
        const list = await api.get<MessagePage>(`/accounts/${accountId}/messages?${p}`);
        await putListPage(accountId, folderPath, {}, list);
        for (const m of list.messages) uids.push(m.uid);
        if (!list.has_more) break;
      } catch (e) {
        if (isOfflineError(e)) break;
        throw e;
      }
    }

    // count finished downloads (3 run in parallel, so the start index would jump around)
    let bodies = 0;
    let finished = 0;
    let stopBodies = false;
    report({ phase: 'bodies', done: 0, total: uids.length });
    await poolMap(uids, 3, async (uid) => {
      if (stopBodies || !networkUp()) {
        stopBodies = true;
        finished += 1;
        report({ phase: 'bodies', done: finished, total: uids.length });
        return;
      }
      try {
        const detail = await api.get<Detail>(`/accounts/${accountId}/messages/${uid}?folder=${encodeURIComponent(folderPath)}`);
        await putDetail(accountId, folderPath, detail);
        bodies += 1;
      } catch (e) {
        if (isOfflineError(e)) stopBodies = true;
        /* skip single failures */
      }
      finished += 1;
      report({ phase: 'bodies', done: finished, total: uids.length });
    });

    // only mark success when we finished online — an interrupted run should retry later
    if (!stopBodies && networkUp()) await rememberPrefetch(accountId);

    return { messages: uids.length, bodies };
  } finally {
    setSyncActivity(null);
  }
}
