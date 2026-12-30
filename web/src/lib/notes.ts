// All notes, in memory and sealed on this device. Every change is made here first and sent
// to the server afterwards, so notes work the same without a connection.

import { useEffect, useSyncExternalStore } from 'react';
import { notifications } from '@mantine/notifications';
import { api, ApiError } from './api';
import { appServer, isDesktopApp } from './desktop';
import { isOfflineError, loadNotes, storeNotes } from './offline';
import { merge, parseNote } from './noteText';

export interface Note {
  key: string;
  title: string;
  folder: string;
  body: string;
  pinned: boolean;
  trashed: boolean;
  rev: number;
  /** address of the public page */
  public: string | null;
  public_theme: string;
  created_at: number;
  updated_at: number;
  /** Not on the server yet. `base` is the text it was made from, to merge with other changes. */
  dirty?: boolean;
  base?: string;
}

interface ServerNote extends Note {
  gone: boolean;
  seq: number;
}

export interface NoteFile {
  key: string;
  name: string;
  mime: string;
  size: number;
  created_at: number;
}

export interface NotesState {
  ready: boolean;
  notes: Map<string, Note>;
  files: NoteFile[];
  canPublish: boolean;
  /** why the last change could not be saved */
  problem: string | null;
  offline: boolean;
}

let state: NotesState = { ready: false, notes: new Map(), files: [], canPublish: false, problem: null, offline: false };
let seq = 0;
const listeners = new Set<() => void>();

function set(patch: Partial<NotesState>) {
  state = { ...state, ...patch };
  listeners.forEach((l) => l());
}

const now = () => Math.floor(Date.now() / 1000);
export const newKey = () => crypto.randomUUID();
export const getNotes = () => state;

/* ---------- on this device ---------- */

const unsaved = new Set<string>();
let saveTimer: ReturnType<typeof setTimeout> | undefined;

function keep(keys: Iterable<string>) {
  for (const k of keys) unsaved.add(k);
  clearTimeout(saveTimer);
  saveTimer = setTimeout(() => void flush(), 300);
}

/** The desktop app keeps what a server has not got yet, as its window may forget everything. */
const inApp = isDesktopApp && !!appServer;
let appHas = false;
let appFailed = false;

async function flush() {
  clearTimeout(saveTimer);
  const keys = [...unsaved];
  unsaved.clear();
  await storeNotes(
    keys.map((k) => [k, state.notes.get(k) ?? null]),
    { seq, files: state.files, can_publish: state.canPublish },
  ).catch(() => keys.forEach((k) => unsaved.add(k))); // no storage in some private windows
  if (!inApp) return;
  const left = [...state.notes.values()].filter((n) => n.dirty);
  if (!left.length && !appHas) return;
  await api.put('/desktop/unsent-notes', left).then(
    () => {
      appHas = left.length > 0;
      appFailed = false;
    },
    () => {
      appFailed = true;
    },
  );
}

/* ---------- with the server ---------- */

let syncing: Promise<void> | null = null;
let again = false;
let pushTimer: ReturnType<typeof setTimeout> | undefined;
/** Notes the server refused as they are; the next edit tries again. */
const refused = new Map<string, Note>();

/** Gets what changed elsewhere, then sends what changed here. */
export function syncNotes(): Promise<void> {
  if (!started) return Promise.resolve();
  if (syncing) {
    again = true;
    return syncing;
  }
  syncing = (async () => {
    do {
      again = false;
      try {
        await pull();
        await push();
        if (state.offline) set({ offline: false });
      } catch (e) {
        if (isOfflineError(e)) set({ offline: true });
        else set({ problem: (e as Error).message });
        break;
      }
    } while (again);
  })().finally(() => {
    syncing = null;
  });
  return syncing;
}

const fromServer = ({ gone: _, seq: __, ...n }: ServerNote): Note => n;

async function pull() {
  // the notes of a restored server that were seen, once it turns out to be one
  let back: Set<string> | null = null;
  for (;;) {
    const r = await api.get<{ notes: ServerNote[]; seq: number; last: number; more: boolean; files: NoteFile[]; can_publish: boolean }>(`/notes?since=${seq}`);
    if (r.last < seq && !back) {
      seq = 0;
      back = new Set();
      continue;
    }
    const notes = new Map(state.notes);
    for (const n of r.notes) {
      const mine = notes.get(n.key);
      if (back) {
        back.add(n.key);
        if (mine && !n.gone && mine.rev >= n.rev && (mine.body !== n.body || mine.title !== n.title || mine.folder !== n.folder)) {
          // newer here, or written anew there: then sending it settles it like any conflict
          notes.set(n.key, { ...mine, public: n.public, dirty: true, ...(mine.rev > n.rev ? { rev: n.rev, base: n.body } : { rev: 0, base: '' }) });
          continue;
        }
      }
      // our own change is newer; sending it finds out whether the two can be merged
      if (mine?.dirty) notes.set(n.key, { ...mine, public: n.public, public_theme: n.public_theme });
      else if (n.gone) notes.delete(n.key);
      else notes.set(n.key, fromServer(n));
    }
    seq = r.seq;
    if (r.notes.length || r.files.length !== state.files.length || r.can_publish !== state.canPublish || !state.ready) {
      set({ notes, files: r.files, canPublish: r.can_publish, ready: true });
    }
    keep(r.notes.map((n) => n.key));
    if (r.more) continue;
    // what the backup did not have yet
    const missing = back && [...state.notes.values()].filter((n) => !back!.has(n.key));
    if (missing?.length) put(missing.map((n) => [n.key, { ...n, rev: 0, base: '', public: null, dirty: true }]));
    return;
  }
}

async function push() {
  const waiting = [...state.notes.values()].filter((x) => x.dirty).map((x) => x.key);
  for (const k of waiting) {
    const n = state.notes.get(k);
    if (!n?.dirty || refused.get(k) === n) continue;
    const { base: _, dirty: __, public: ___, public_theme: ____, key, ...body } = n;
    const res = await fetch(`/api/notes/${key}`, {
      method: 'PUT',
      credentials: 'same-origin',
      headers: { 'content-type': 'application/json' },
      body: JSON.stringify(body),
    });
    const data = await res.json().catch(() => null);
    if (res.ok) settle(n, data as ServerNote);
    else if (res.status === 409 && data?.note) conflict(n, data.note as ServerNote);
    else if (res.status >= 500 || res.status === 401 || res.status === 408) throw new ApiError(res.status, data?.error || 'The notes could not be saved');
    else {
      refused.set(key, n);
      set({ problem: `“${n.title}”: ${data?.error || 'could not be saved'}` });
    }
  }
}

function put(changes: [string, Note | null][]) {
  const notes = new Map(state.notes);
  for (const [k, n] of changes) n ? notes.set(k, n) : notes.delete(k);
  set({ notes });
  keep(changes.map(([k]) => k));
}

/** The server has `sent`. Someone may have typed on meanwhile. */
function settle(sent: Note, saved: ServerNote) {
  refused.delete(sent.key);
  if (state.problem) set({ problem: null });
  const cur = state.notes.get(sent.key);
  if (!cur) return;
  put([[sent.key, cur === sent ? fromServer(saved) : { ...cur, rev: saved.rev, base: sent.body, public: saved.public }]]);
}

/** The note was changed on another device too. */
function conflict(sent: Note, theirs: ServerNote) {
  again = true;
  const cur = state.notes.get(sent.key) ?? sent;
  const copy = (): [string, Note] => {
    const key = newKey();
    const when = new Date().toLocaleString(undefined, { day: 'numeric', month: 'short', hour: '2-digit', minute: '2-digit' }).replace(/[/:]/g, '.');
    return [key, { ...cur, key, title: freeTitle(`${cur.title} (my copy, ${when})`), rev: 0, public: null, dirty: true, base: '' }];
  };
  if (theirs.gone) {
    // deleted there, written here: the words are worth more
    put(cur.trashed ? [[sent.key, null]] : [[sent.key, null], copy()]);
    return;
  }
  const body = merge(cur.base ?? '', cur.body, theirs.body);
  if (body !== null) {
    put([[sent.key, { ...cur, body, base: theirs.body, rev: theirs.rev, public: theirs.public }]]);
    return;
  }
  put([[sent.key, fromServer(theirs)], copy()]);
  notifications.show({ autoClose: 15000, title: 'Changed in two places', message: `“${cur.title}” was changed on another device in the same lines. Your version is kept as a second note.` });
}

/* ---------- starting ---------- */

let started = false;

async function start() {
  if (started) return;
  started = true;
  try {
    const c = await loadNotes<Note>();
    if (c.state) {
      seq = c.state.seq;
      // written while the cache was still loading
      const notes = new Map(c.notes.map((n) => [n.key, n]));
      for (const [k, n] of state.notes) notes.set(k, n);
      set({ notes, files: c.state.files as NoteFile[], canPublish: c.state.can_publish, ready: true });
    }
  } catch {
    /* no copy on this device */
  }
  if (inApp) {
    const left = await api.get<Note[]>('/desktop/unsent-notes').catch(() => []);
    appHas = left.length > 0;
    const lost = left.filter((n) => !state.notes.get(n.key)?.dirty);
    if (lost.length) put(lost.map((n) => [n.key, n]));
  }
  await syncNotes();
  if (!state.ready) set({ ready: true });
  window.addEventListener('online', () => void syncNotes());
  document.addEventListener('visibilitychange', () => void (document.visibilityState === 'visible' ? syncNotes() : flush()));
  window.addEventListener('pagehide', () => void flush());
  setInterval(() => {
    if (state.offline || [...state.notes.values()].some((n) => n.dirty)) void syncNotes();
  }, 30_000);
}

export function useNotes(): NotesState {
  useEffect(() => void start(), []);
  return useSyncExternalStore(
    (l) => {
      listeners.add(l);
      return () => listeners.delete(l);
    },
    () => state,
  );
}

/** Loads the notes for something that is not a page of them, such as "Save as note". */
export const startNotes = start;

/** After the copy on this device was deleted. */
export function reloadNotes() {
  seq = 0;
  void syncNotes();
}

/** Before this device forgets everything: false if notes would be lost and the person wants to keep them. */
export async function safeToLeave(): Promise<boolean> {
  if (!started) return true;
  await syncNotes();
  await flush();
  return (inApp && !appFailed) || safeToClear();
}

export async function safeToClear(): Promise<boolean> {
  await start();
  if (state.offline || [...state.notes.values()].some((n) => n.dirty)) await syncNotes();
  const left = [...state.notes.values()].filter((n) => n.dirty).length;
  return !left || window.confirm(`${left === 1 ? 'One note has' : `${left} notes have`} changes that are only on this device. Delete them?`);
}

/* ---------- changes ---------- */

export function updateNote(key: string, patch: Partial<Pick<Note, 'title' | 'folder' | 'body' | 'pinned' | 'trashed'>>) {
  const n = state.notes.get(key);
  if (!n || Object.entries(patch).every(([k, v]) => n[k as keyof Note] === v)) return;
  const text = ('body' in patch && patch.body !== n.body) || ('title' in patch && patch.title !== n.title);
  put([[key, { ...n, ...patch, updated_at: text ? now() : n.updated_at, base: n.dirty ? n.base : n.body, dirty: true }]]);
  clearTimeout(pushTimer);
  pushTimer = setTimeout(() => void syncNotes(), 900);
}

const taken = (title: string, not?: string) => {
  const t = title.toLowerCase();
  return [...state.notes.values()].some((n) => n.key !== not && !n.trashed && n.title.toLowerCase() === t);
};

/** Characters that would break a link to the note. */
export const cleanTitle = (t: string) => t.replace(/[[\]|#^/\\\n\r\t]+/g, ' ').replace(/\s+/g, ' ').trim().slice(0, 200);

export function freeTitle(wanted: string, not?: string): string {
  const base = cleanTitle(wanted) || 'Untitled';
  if (!taken(base, not)) return base;
  for (let i = 2; ; i++) if (!taken(`${base} ${i}`, not)) return `${base} ${i}`;
}

interface NewNote {
  title: string;
  folder?: string;
  body?: string;
  at?: number;
}

const make = (n: NewNote): Note => ({
  key: newKey(), title: n.title, folder: n.folder ?? '', body: n.body ?? '', pinned: false, trashed: false, rev: 0, public: null,
  public_theme: '', created_at: n.at ?? now(), updated_at: n.at ?? now(), dirty: true, base: '',
});

export function addNote(n: Partial<NewNote>): Note {
  const note = make({ ...n, title: freeTitle(n.title ?? 'Untitled') });
  put([[note.key, note]]);
  clearTimeout(pushTimer);
  pushTimer = setTimeout(() => void syncNotes(), 900);
  return note;
}

/** Imported notes keep their titles, as links may name the folder. The same note twice is skipped. */
export function addNotes(list: NewNote[]): number {
  const path = (n: NewNote) => `${n.folder ?? ''}/${n.title}`.toLowerCase();
  const known = new Map([...state.notes.values()].filter((n) => !n.trashed).map((n) => [path(n), n.body]));
  const added: Note[] = [];
  for (const raw of list) {
    let n = { ...raw, title: cleanTitle(raw.title) || 'Untitled' };
    if (known.get(path(n)) === n.body) continue;
    for (let i = 2; known.has(path(n)); i++) n = { ...n, title: `${cleanTitle(raw.title)} ${i}` };
    known.set(path(n), n.body ?? '');
    added.push(make(n));
  }
  put(added.map((n) => [n.key, n]));
  void syncNotes();
  return added.length;
}

/** A new title also goes into the links of the other notes. Returns how many were changed. */
export function renameNote(key: string, wanted: string): number {
  const n = state.notes.get(key);
  if (!n || !cleanTitle(wanted) || cleanTitle(wanted) === n.title) return 0;
  const title = freeTitle(wanted, key);
  const find = resolver(state.notes);
  let changed = 0;
  for (const o of state.notes.values()) {
    if (!parseNote(o).links.some((l) => find(l.target)?.key === key)) continue;
    const body = o.body.replace(/(\[\[)([^[\]|#\n]+)(?=[\]|#])/g, (all, open: string, target: string) => {
      if (find(target)?.key !== key) return all;
      const dir = target.lastIndexOf('/');
      return open + (dir < 0 ? '' : target.slice(0, dir + 1)) + title;
    });
    updateNote(o.key, { body });
    changed++;
  }
  updateNote(key, { title });
  return changed;
}

export function moveFolder(from: string, to: string) {
  for (const n of state.notes.values()) {
    if (n.folder === from || n.folder.startsWith(`${from}/`)) updateNote(n.key, { folder: (to + n.folder.slice(from.length)).replace(/^\//, '') });
  }
}

export async function purgeNote(key: string) {
  const n = state.notes.get(key);
  if (!n) return;
  if (n.rev === 0) return put([[key, null]]); // the server never heard of it
  if (n.dirty) await syncNotes();
  await api.del(`/notes/${key}`);
  put([[key, null]]);
}

export async function publishNote(key: string, on: boolean, theme: string) {
  // the page must show what is on the screen
  if (state.notes.get(key)?.dirty) await syncNotes();
  const saved = await api.put<ServerNote>(`/notes/${key}/public`, { on, theme });
  const cur = state.notes.get(key);
  if (cur) put([[key, { ...cur, public: saved.public, public_theme: saved.public_theme }]]);
}

/* ---------- files ---------- */

export const fileUrl = (f: NoteFile) => `/api/notes/files/${f.key}`;

/** Stores a file and returns the name to write in the note. */
export async function addFile(file: File): Promise<string> {
  if (file.size > 25 * 1024 * 1024) throw new Error(`“${file.name}” is larger than 25 MB`);
  const clean = (file.name || 'picture.png').replace(/[[\]|#^/\\]+/g, ' ').trim();
  const same = state.files.find((f) => f.name === clean && f.size === file.size);
  if (same) return same.name;
  const [stem, ext] = /^(.*?)(\.\w+)?$/.exec(clean)!.slice(1);
  let name = clean;
  for (let i = 2; state.files.some((f) => f.name.toLowerCase() === name.toLowerCase()); i++) name = `${stem} ${i}${ext ?? ''}`;
  const saved = await api.upload<NoteFile>(`/notes/files/${newKey()}?name=${encodeURIComponent(name)}`, file);
  set({ files: [...state.files.filter((f) => f.key !== saved.key), saved] });
  keep([]);
  return saved.name;
}

export async function deleteFile(key: string) {
  await api.del(`/notes/files/${key}`);
  set({ files: state.files.filter((f) => f.key !== key) });
  keep([]);
}

/** Finds the note behind [[a link]]: by path, else by title. */
export function resolver(notes: Map<string, Note>) {
  const byTitle = new Map<string, Note>();
  const byPath = new Map<string, Note>();
  for (const n of notes.values()) {
    if (n.trashed) continue;
    const t = n.title.toLowerCase();
    if (!byTitle.has(t)) byTitle.set(t, n);
    byPath.set(`${n.folder}/${n.title}`.toLowerCase(), n);
  }
  return (target: string): Note | undefined => {
    const t = target.trim().replace(/\.md$/i, '').toLowerCase();
    return byPath.get(t) ?? byTitle.get(t) ?? byTitle.get(t.split('/').pop()!);
  };
}
