import { useCallback, useEffect } from 'react';
import { loadServerSync, onSyncEvent } from '../lib/syncProgress';
import { queryOptions, useInfiniteQuery, useMutation, useQueries, useQuery, useQueryClient, type QueryClient } from '@tanstack/react-query';
import { notifications } from '@mantine/notifications';
import { useNavigate } from 'react-router';
import { appServer, getDesktop, isDesktopApp } from '../lib/desktop';
import {
  api,
  ApiError,
  type Account,
  type ContactInfo,
  type OutboxItem,
  type Prefs,
  type Followup, type SnoozedItem,
  type Summary,
  type OAuthProviders,
  type Detail,
  type Folder,
  type Identity,
  type MailAction,
  type Me,
  type MessagePage,
  type SetupStatus,
} from '../lib/api';
import {
  autoPrefetchAccounts,
  ensureOfflineUser,
  getBootstrap,
  getDetail,
  getFolders,
  getListPage,
  isOfflineError,
  markServingCache,
  putBootstrap,
  putDetail,
  putFolders,
  putListPage,
} from '../lib/offline';
import { applyPendingPrefs, cachePrefsLocally, flushPendingPrefs, queuePrefsPatch } from '../lib/userPrefs';

export const keys = {
  status: ['status'] as const,
  me: ['me'] as const,
  accounts: ['accounts'] as const,
  identities: ['identities'] as const,
  folders: (acc: number) => ['folders', acc] as const,
  messages: (acc: number, folder: string, filters: MessageFilters) => ['messages', acc, folder, filters] as const,
  message: (acc: number, folder: string, uid: number) => ['message', acc, folder, uid] as const,
};

export interface MessageFilters {
  q?: string;
  to?: string;
  unread?: boolean;
  flagged?: boolean;
  /** inbox tab */
  category?: string;
}

const INBOX_STUB: Folder[] = [
  {
    path: 'INBOX',
    name: 'Inbox',
    special: 'inbox',
    delimiter: '/',
    selectable: true,
    unread: 0,
    total: null,
  },
];

/** Drop IndexedDB data into React Query only when that key is still empty (cache → screen → network). */
function fillIfEmpty<T>(qc: ReturnType<typeof useQueryClient>, key: readonly unknown[], value: T): boolean {
  if (qc.getQueryData(key) != null) return false;
  // old on purpose: the query still asks the network
  qc.setQueryData(key, value, { updatedAt: 0 });
  markServingCache(true);
  return true;
}

/**
 * Paint the last session + folder lists from the sealed device cache immediately,
 * then the live queries below refresh with network data when available.
 */
export function useSeedFromCache() {
  const qc = useQueryClient();
  useEffect(() => {
    let cancelled = false;
    void (async () => {
      const boot = await getBootstrap();
      if (cancelled || !boot?.me) return;
      await ensureOfflineUser(boot.me.id).catch(() => {});
      if (cancelled) return;
      fillIfEmpty(qc, keys.me, boot.me);
      // an old empty list would lead to the welcome page although there are accounts by now
      if (boot.accounts.length) fillIfEmpty(qc, keys.accounts, boot.accounts);
      if (boot.identities.length) fillIfEmpty(qc, keys.identities, boot.identities);
      fillIfEmpty(qc, keys.status, boot.status);
      await Promise.all(
        boot.accounts.map(async (a) => {
          const folders = await getFolders(a.id);
          if (cancelled || !folders) return;
          fillIfEmpty(qc, keys.folders(a.id), folders);
        }),
      );
    })();
    return () => {
      cancelled = true;
    };
  }, [qc]);
}

export const useStatus = () =>
  useQuery({
    queryKey: keys.status,
    queryFn: async () => {
      try {
        const status = await api.get<SetupStatus>('/setup/status');
        void putBootstrap({ status });
        return status;
      } catch (e) {
        if (!isOfflineError(e)) throw e;
        const boot = await getBootstrap();
        if (boot?.status) {
          markServingCache(true);
          return boot.status;
        }
        throw e;
      }
    },
    staleTime: 60_000,
  });

export const useOAuthProviders = () =>
  useQuery({ queryKey: ['oauth-providers'], queryFn: () => api.get<OAuthProviders>('/oauth/providers'), staleTime: Infinity });

export const useMe = () =>
  useQuery({
    queryKey: keys.me,
    queryFn: async () => {
      try {
        const me = await api.get<Me>('/auth/me');
        await ensureOfflineUser(me.id).catch(() => {});
        void putBootstrap({ me });
        return me;
      } catch (e) {
        if (e instanceof ApiError && e.status === 401) return null;
        if (isOfflineError(e)) {
          const boot = await getBootstrap();
          if (boot?.me) {
            await ensureOfflineUser(boot.me.id).catch(() => {});
            markServingCache(true);
            return boot.me;
          }
        }
        throw e;
      }
    },
    staleTime: 60_000,
  });

export const useAccounts = (enabled = true) =>
  useQuery({
    queryKey: keys.accounts,
    queryFn: async () => {
      try {
        const accounts = await api.get<Account[]>('/accounts');
        void putBootstrap({ accounts });
        return accounts;
      } catch (e) {
        if (!isOfflineError(e)) throw e;
        const boot = await getBootstrap();
        if (boot?.accounts) {
          markServingCache(true);
          return boot.accounts;
        }
        throw e;
      }
    },
    enabled,
    staleTime: 60_000,
  });

export const useIdentities = () =>
  useQuery({
    queryKey: keys.identities,
    queryFn: async () => {
      try {
        const identities = await api.get<Identity[]>('/identities');
        void putBootstrap({ identities });
        return identities;
      } catch (e) {
        if (!isOfflineError(e)) throw e;
        const boot = await getBootstrap();
        if (boot?.identities) {
          markServingCache(true);
          return boot.identities;
        }
        throw e;
      }
    },
    staleTime: 60_000,
  });

export const useFolders = (accountId: number | undefined) => {
  const qc = useQueryClient();
  useEffect(() => {
    if (!accountId) return;
    let cancelled = false;
    void getFolders(accountId).then((cached) => {
      if (cancelled || !cached) return;
      fillIfEmpty(qc, keys.folders(accountId), cached);
    });
    return () => {
      cancelled = true;
    };
  }, [accountId, qc]);

  return useQuery(foldersQuery(qc, accountId));
};

const foldersQuery = (qc: QueryClient, accountId: number | undefined) =>
  queryOptions({
    queryKey: keys.folders(accountId ?? 0),
    queryFn: async (): Promise<Folder[]> => {
      try {
        const folders = (await api.get<{ folders: Folder[] }>(`/accounts/${accountId}/folders`)).folders;
        markServingCache(false);
        void putFolders(accountId!, folders);
        return folders;
      } catch (e) {
        if (!isOfflineError(e) || !accountId) throw e;
        const cached = await getFolders(accountId);
        markServingCache(true);
        // keep the shell usable; inbox still loads from the message cache when present
        return cached ?? qc.getQueryData<Folder[]>(keys.folders(accountId)) ?? INBOX_STUB;
      }
    },
    enabled: !!accountId,
    staleTime: 30_000,
  });

/** Mailboxes whose login also opens Exchange calendars, contacts and tasks; real Exchange first. */
export const exchangeLogins = (accounts: Account[]) =>
  accounts.filter((a) => !a.shared && (a.auth_type === 'ews' || a.auth_type === 'password')).sort((a, b) => Number(b.auth_type === 'ews') - Number(a.auth_type === 'ews'));

/** Pseudo account id for the unified inbox. */
export const UNIFIED = -1;

export const useOutbox = () =>
  useQuery({
    queryKey: ['outbox'],
    queryFn: async () => {
      try {
        return await api.get<OutboxItem[]>('/outbox');
      } catch (e) {
        if (isOfflineError(e)) return [];
        throw e;
      }
    },
    refetchInterval: 15_000,
  });
export const useFollowups = () =>
  useQuery({
    queryKey: ['followups'],
    queryFn: async () => {
      try {
        return await api.get<Followup[]>('/followups');
      } catch (e) {
        if (isOfflineError(e)) return [];
        throw e;
      }
    },
  });
export const useSnoozed = () =>
  useQuery({
    queryKey: ['snoozed'],
    queryFn: async () => {
      try {
        return await api.get<SnoozedItem[]>('/snoozed');
      } catch (e) {
        if (isOfflineError(e)) return [];
        throw e;
      }
    },
  });
export const useContacts = () =>
  useQuery({
    queryKey: ['contacts'],
    queryFn: async () => {
      try {
        return await api.get<ContactInfo[]>('/contacts');
      } catch (e) {
        if (isOfflineError(e)) return [];
        throw e;
      }
    },
    staleTime: 5 * 60_000,
  });
const OFFLINE_PREFS: Prefs = {
  undo_seconds: 10,
  background: 'none',
  glass: false,
  style: 'float',
  glass_amount: 0,
  bg_dim: 55,
  remote_avatars: true,
  confirm_delete: true,
  theme: 'dark',
  accent: 'blue',
  sidebar_width: 248,
  collapsed_accounts: [],
  last_account: null,
  dismissed: [],
};

export const usePrefs = () =>
  useQuery({
    queryKey: ['prefs'],
    queryFn: async () => {
      try {
        const flushed = await flushPendingPrefs();
        if (flushed) return flushed;
        return applyPendingPrefs(await api.get<Prefs>('/prefs'));
      } catch (e) {
        if (!isOfflineError(e)) throw e;
        markServingCache(true);
        return applyPendingPrefs({ ...OFFLINE_PREFS });
      }
    },
  });

/** Optimistically updates the cached prefs, saves them, and rolls back on failure.
 * Offline: keeps the local change and queues it for upload when the network returns
 * (so expanding a mailbox doesn't snap shut after a failed prefs PUT). */
export function useSavePrefs() {
  const qc = useQueryClient();
  return useCallback(
    async (patch: Partial<Prefs>) => {
      const prev = qc.getQueryData<Prefs>(['prefs']);
      const optimistic = prev ? applyPendingPrefs({ ...prev, ...patch }) : null;
      if (optimistic) {
        qc.setQueryData(['prefs'], optimistic);
        cachePrefsLocally(optimistic);
      }
      try {
        const next = await api.put<Prefs>('/prefs', patch);
        qc.setQueryData(['prefs'], next);
        cachePrefsLocally(next);
        return next;
      } catch (e) {
        if (isOfflineError(e)) {
          queuePrefsPatch(patch);
          if (optimistic) return optimistic;
        }
        if (prev) qc.setQueryData(['prefs'], prev);
        throw e;
      }
    },
    [qc],
  );
}

export const useThread = (accountId: number, folder: string, uid: number | undefined) =>
  useQuery({
    queryKey: ['thread', accountId, folder, uid],
    queryFn: () => api.get<Summary[]>(`/accounts/${accountId}/messages/${uid}/thread?folder=${encodeURIComponent(folder)}`),
    enabled: !!uid && accountId > 0,
    staleTime: 60_000,
  });

export function useMessages(accountId: number, folder: string, filters: MessageFilters) {
  const qc = useQueryClient();
  const filterKey = `${filters.q || ''}|${filters.to || ''}|${filters.unread ? 1 : 0}|${filters.flagged ? 1 : 0}|${filters.category || ''}`;
  useEffect(() => {
    if (accountId === UNIFIED || accountId <= 0) return;
    let cancelled = false;
    void getListPage(accountId, folder, filters, 0).then((page) => {
      if (cancelled || !page) return;
      const key = keys.messages(accountId, folder, filters);
      if (qc.getQueryData(key) == null) {
        qc.setQueryData(key, { pages: [page], pageParams: [0] });
        markServingCache(true);
      }
    });
    return () => {
      cancelled = true;
    };
    // filterKey stands in for the filters object so we don't reseed every render
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [accountId, folder, filterKey, qc]);

  return useInfiniteQuery({
    queryKey: keys.messages(accountId, folder, filters),
    initialPageParam: 0,
    queryFn: async ({ pageParam }) => {
      const p = new URLSearchParams({ folder, page: String(pageParam), page_size: '40', threads: 'true' });
      if (filters.q) p.set('q', filters.q);
      if (filters.to) p.set('to', filters.to);
      if (filters.unread) p.set('unread', 'true');
      if (filters.flagged) p.set('flagged', 'true');
      if (filters.category) p.set('category', filters.category);
      try {
        const page =
          accountId === UNIFIED
            ? await api.get<MessagePage>(`/unified?${p}`)
            : await api.get<MessagePage>(`/accounts/${accountId}/messages?${p}`);
        markServingCache(false);
        if (accountId !== UNIFIED) void putListPage(accountId, folder, { ...filters }, page);
        return page;
      } catch (e) {
        if (!isOfflineError(e) || accountId === UNIFIED) throw e;
        const cached = await getListPage(accountId, folder, { ...filters }, pageParam as number);
        if (!cached) throw new Error('This mailbox isn’t available offline yet. Open it online once to save a copy.');
        markServingCache(true);
        return cached;
      }
    },
    getNextPageParam: (last) => (last.has_more ? (last.next ?? last.page + 1) : undefined),
    enabled: accountId > 0 || accountId === UNIFIED,
  });
}

export const useMessage = (accountId: number, folder: string, uid: number | undefined) => {
  const qc = useQueryClient();
  useEffect(() => {
    if (!uid || accountId <= 0) return;
    let cancelled = false;
    void getDetail(accountId, folder, uid).then((cached) => {
      if (cancelled || !cached) return;
      fillIfEmpty(qc, keys.message(accountId, folder, uid), cached);
    });
    return () => {
      cancelled = true;
    };
  }, [accountId, folder, uid, qc]);

  return useQuery({
    queryKey: keys.message(accountId, folder, uid ?? 0),
    queryFn: async () => {
      try {
        const detail = await api.get<Detail>(`/accounts/${accountId}/messages/${uid}?folder=${encodeURIComponent(folder)}`);
        markServingCache(false);
        void putDetail(accountId, folder, detail);
        return detail;
      } catch (e) {
        if (!isOfflineError(e) || !uid) throw e;
        const cached = await getDetail(accountId, folder, uid);
        if (!cached) throw e;
        markServingCache(true);
        return cached;
      }
    },
    enabled: !!uid && accountId > 0,
    staleTime: 5 * 60_000,
  });
};

export function useMailAction(accountId: number, folder: string) {
  const qc = useQueryClient();
  return useMutation({
    mutationFn: (v: { uids: number[]; action: MailAction; to?: string }) =>
      api.post(`/accounts/${accountId}/actions`, { folder, ...v }),
    onMutate: async ({ uids, action }) => {
      // optimistic update of the list
      const patch: Record<string, unknown> | null =
        action === 'read' ? { seen: true } : action === 'unread' ? { seen: false } : action === 'flag' ? { flagged: true } : action === 'unflag' ? { flagged: false } : null;
      const removes = ['move', 'delete', 'archive', 'spam'].includes(action);
      qc.setQueriesData<any>({ queryKey: ['messages', accountId, folder] }, (old: any) => {
        if (!old?.pages) return old;
        return {
          ...old,
          pages: old.pages.map((p: MessagePage) => ({
            ...p,
            messages: removes
              ? p.messages.filter((m) => !uids.includes(m.uid))
              : p.messages.map((m) => (uids.includes(m.uid) && patch ? { ...m, ...patch } : m)),
          })),
        };
      });
      if (patch) {
        for (const uid of uids) {
          qc.setQueryData<Detail>(keys.message(accountId, folder, uid), (d) => (d ? { ...d, ...patch } : d));
        }
      }
    },
    onError: (e: Error) => {
      notifications.show({ color: 'red', title: 'Action failed', message: e.message });
      qc.invalidateQueries({ queryKey: ['messages', accountId] });
    },
    onSettled: () => {
      qc.invalidateQueries({ queryKey: keys.folders(accountId) });
      qc.invalidateQueries({ queryKey: ['messages', accountId, 'tab-counts'] });
    },
  });
}

/** Background-download recent Inbox into the sealed offline cache. */
export function useAutoOfflinePrefetch(enabled: boolean) {
  const { data: accounts } = useAccounts(enabled);
  useEffect(() => {
    if (!enabled || !accounts?.length) return;
    const ids = accounts.map((a) => a.id);
    const run = () => {
      void autoPrefetchAccounts(ids);
    };
    // let the UI settle first
    const t = window.setTimeout(run, 2500);
    const onOnline = () => run();
    const onVisible = () => {
      if (document.visibilityState === 'visible') run();
    };
    window.addEventListener('online', onOnline);
    document.addEventListener('visibilitychange', onVisible);
    return () => {
      window.clearTimeout(t);
      window.removeEventListener('online', onOnline);
      document.removeEventListener('visibilitychange', onVisible);
    };
  }, [enabled, accounts]);
}

/** Live updates from the server (new mail, changes from other devices). */
export function useLiveEvents(enabled: boolean) {
  const qc = useQueryClient();
  useEffect(() => {
    if (!enabled) return;
    let es: EventSource | null = null;
    let retry: ReturnType<typeof setTimeout> | undefined;
    let closed = false;
    const connect = () => {
      void loadServerSync();
      es = new EventSource('/api/events', { withCredentials: true });
      es.onmessage = (ev) => {
        let data: any;
        try {
          data = JSON.parse(ev.data);
        } catch {
          return;
        }
        if (data.type === 'new_mail' || data.type === 'mailbox_changed' || data.type === 'flags_changed') {
          qc.invalidateQueries({ queryKey: ['messages', data.account_id] });
          qc.invalidateQueries({ queryKey: ['messages', UNIFIED] });
          qc.invalidateQueries({ queryKey: keys.folders(data.account_id) });
          qc.invalidateQueries({ queryKey: ['snoozed'] });
          if (data.type === 'new_mail' && typeof data.account_id === 'number') {
            void autoPrefetchAccounts([data.account_id], { force: true, pages: 1 });
          }
        }
        if (data.type === 'sync_progress') {
          onSyncEvent(data);
          return;
        }
        if (data.type === 'notes_changed') void import('../lib/notes').then((n) => n.syncNotes());
        if (data.type === 'followups_changed') qc.invalidateQueries({ queryKey: ['followups'] });
        if (data.type === 'outbox_changed') {
          qc.invalidateQueries({ queryKey: ['outbox'] });
          qc.invalidateQueries({ queryKey: ['contacts'] });
        }
      };
      es.onerror = () => {
        es?.close();
        if (!closed) retry = setTimeout(connect, 5000);
      };
    };
    connect();
    const onVisible = () => {
      if (document.visibilityState === 'visible') qc.invalidateQueries({ queryKey: ['messages'] });
    };
    document.addEventListener('visibilitychange', onVisible);
    return () => {
      closed = true;
      es?.close();
      clearTimeout(retry);
      document.removeEventListener('visibilitychange', onVisible);
    };
  }, [enabled, qc]);
}

/** Desktop app: pages opened from notifications, the tray and mailto: links, and the unread count on the icon. */
export function useDesktopApp(enabled: boolean) {
  const navigate = useNavigate();
  const qc = useQueryClient();
  useEffect(() => {
    if (!isDesktopApp) return;
    const w = window as { __pmNavigate?: (path: string) => void; __pmDownloaded?: (name: string, ok: boolean) => void };
    w.__pmNavigate = (path) => void navigate(path);
    w.__pmDownloaded = (name, ok) => {
      const id = `download-${Date.now()}`;
      notifications.show({
        id,
        message: ok ? `${name} is in your Downloads folder. Click to show it.` : `${name || 'The file'} could not be downloaded`,
        onClick: () => {
          notifications.hide(id);
          if (ok) void api.post('/desktop/reveal').catch(() => {});
        },
        style: ok ? { cursor: 'pointer' } : undefined,
      });
    };
    return () => {
      delete w.__pmNavigate;
      delete w.__pmDownloaded;
    };
  }, [navigate]);
  useEffect(() => {
    if (!enabled || !appServer) return;
    // with a server, Gmail and Outlook mailboxes are connected in the browser: look when coming back
    const onFocus = () => {
      void qc.invalidateQueries({ queryKey: keys.accounts });
      void qc.invalidateQueries({ queryKey: keys.identities });
    };
    window.addEventListener('focus', onFocus);
    return () => window.removeEventListener('focus', onFocus);
  }, [enabled, qc]);
  const { data: accounts = [] } = useAccounts();
  const unread = useQueries({
    queries: enabled && isDesktopApp ? accounts.map((a) => foldersQuery(qc, a.id)) : [],
    combine: (all) =>
      all.reduce((n, q) => n + (q.data?.find((f) => f.special === 'inbox' || f.path.toUpperCase() === 'INBOX')?.unread ?? 0), 0),
  });
  useEffect(() => {
    if (enabled && isDesktopApp) void api.post('/desktop/badge', { count: unread }).catch(() => {});
  }, [enabled, unread]);
  const { data: desktop } = useQuery({ queryKey: ['desktop'], queryFn: getDesktop, enabled: enabled && isDesktopApp });
  const locks = !!desktop?.pin && desktop.prefs.lock_after > 0;
  useEffect(() => {
    if (!locks) return;
    let last = 0;
    const used = () => {
      if (Date.now() - last < 20_000) return;
      last = Date.now();
      void api.post('/desktop/active').catch(() => {});
    };
    const events = ['pointermove', 'pointerdown', 'keydown', 'wheel'] as const;
    events.forEach((e) => window.addEventListener(e, used, { passive: true, capture: true }));
    return () => events.forEach((e) => window.removeEventListener(e, used, { capture: true }));
  }, [locks]);
}

/** Notification clicks are forwarded by the service worker; route inside the open app. */
export function useServiceWorkerNavigation() {
  const navigate = useNavigate();
  const qc = useQueryClient();
  useEffect(() => {
    if (!('serviceWorker' in navigator)) return;
    const onMsg = (ev: MessageEvent) => {
      if (ev.data?.type === 'navigate' && typeof ev.data.url === 'string') navigate(ev.data.url);
      if (ev.data?.type === 'push') qc.invalidateQueries({ queryKey: ['messages'] });
    };
    navigator.serviceWorker.addEventListener('message', onMsg);
    return () => navigator.serviceWorker.removeEventListener('message', onMsg);
  }, [navigate, qc]);
}
