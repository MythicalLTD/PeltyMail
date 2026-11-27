//! Server-side mailbox sync progress (the background message index), fed by live
//! `sync_progress` events and an initial `/sync` request. Read by the status bar.

import { api } from './api';

export interface ServerSync {
  account_id: number;
  folder: string;
  done: number;
  total: number;
}

let state: ServerSync[] = [];
const listeners = new Set<() => void>();

function emit() {
  listeners.forEach((fn) => fn());
}

export function getServerSync(): ServerSync[] {
  return state;
}

export function subscribeServerSync(fn: () => void): () => void {
  listeners.add(fn);
  return () => {
    listeners.delete(fn);
  };
}

/** Applies one `sync_progress` event from /api/events. */
export function onSyncEvent(e: { account_id?: number; folder?: string; done?: number; total?: number; finished?: boolean }) {
  if (typeof e.account_id !== 'number') return;
  const rest = state.filter((s) => s.account_id !== e.account_id);
  if (e.finished || typeof e.total !== 'number' || e.total <= 0) {
    state = rest;
  } else {
    state = [...rest, { account_id: e.account_id, folder: e.folder ?? '', done: e.done ?? 0, total: e.total }];
  }
  emit();
}

/** Picks up a sync that was already running before this tab connected. */
export async function loadServerSync(): Promise<void> {
  try {
    const { progress } = await api.get<{ progress: ServerSync[] }>('/sync');
    state = progress ?? [];
    emit();
  } catch {
    /* offline or older server: no status */
  }
}
