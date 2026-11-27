import { useCallback, useEffect } from 'react';
import { loadServerSync, onSyncEvent } from '../lib/syncProgress';
import { useInfiniteQuery, useMutation, useQuery, useQueryClient } from '@tanstack/react-query';
import { notifications } from '@mantine/notifications';
import { useNavigate } from 'react-router';
import {
  api,
  ApiError,
  type Account,
  type ContactInfo,
  type OutboxItem,
  type Prefs,
  type SnoozedItem,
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
  getDetail,
  getFolders,
  getListPage,
  isOfflineError,
  markServingCache,
  putDetail,
  putFolders,
  putListPage,
} from '../lib/offline';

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
}

export const useStatus = () => useQuery({ queryKey: keys.status, queryFn: () => api.get<SetupStatus>('/setup/status') });

export const useOAuthProviders = () =>
  useQuery({ queryKey: ['oauth-providers'], queryFn: () => api.get<OAuthProviders>('/oauth/providers'), staleTime: Infinity });

export const useMe = () =>
  useQuery({
    queryKey: keys.me,
    queryFn: async () => {
      try {
        const me = await api.get<Me>('/auth/me');
        await ensureOfflineUser(me.id).catch(() => {});
        return me;
      } catch (e) {
        if (e instanceof ApiError && e.status === 401) return null;
        throw e;
      }
    },
    staleTime: 60_000,
  });

export const useAccounts = (enabled = true) =>
  useQuery({ queryKey: keys.accounts, queryFn: () => api.get<Account[]>('/accounts'), enabled });

export const useIdentities = () => useQuery({ queryKey: keys.identities, queryFn: () => api.get<Identity[]>('/identities') });

export const useFolders = (accountId: number | undefined) =>
  useQuery({
    queryKey: keys.folders(accountId ?? 0),
    queryFn: async () => {
      try {
        const folders = (await api.get<{ folders: Folder[] }>(`/accounts/${accountId}/folders`)).folders;
        markServingCache(false);
        void putFolders(accountId!, folders);
        return folders;
      } catch (e) {
        if (!isOfflineError(e) || !accountId) throw e;
        const cached = await getFolders(accountId);
        if (!cached) throw e;
        markServingCache(true);
        return cached;
      }
    },
    enabled: !!accountId,
    staleTime: 30_000,
  });

/** Pseudo account id for the unified inbox. */
export const UNIFIED = -1;

export const useOutbox = () => useQuery({ queryKey: ['outbox'], queryFn: () => api.get<OutboxItem[]>('/outbox'), refetchInterval: 15_000 });
export const useSnoozed = () => useQuery({ queryKey: ['snoozed'], queryFn: () => api.get<SnoozedItem[]>('/snoozed') });
export const useContacts = () => useQuery({ queryKey: ['contacts'], queryFn: () => api.get<ContactInfo[]>('/contacts'), staleTime: 5 * 60_000 });
export const usePrefs = () => useQuery({ queryKey: ['prefs'], queryFn: () => api.get<Prefs>('/prefs') });

/** Optimistically updates the cached prefs, saves them, and rolls back on failure. */
export function useSavePrefs() {
  const qc = useQueryClient();
  return useCallback(
    async (patch: Partial<Prefs>) => {
      const prev = qc.getQueryData<Prefs>(['prefs']);
      if (prev) qc.setQueryData(['prefs'], { ...prev, ...patch });
      try {
        const next = await api.put<Prefs>('/prefs', patch);
        qc.setQueryData(['prefs'], next);
        return next;
      } catch (e) {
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
  return useInfiniteQuery({
    queryKey: keys.messages(accountId, folder, filters),
    initialPageParam: 0,
    queryFn: async ({ pageParam }) => {
      const p = new URLSearchParams({ folder, page: String(pageParam), page_size: '40', threads: 'true' });
      if (filters.q) p.set('q', filters.q);
      if (filters.to) p.set('to', filters.to);
      if (filters.unread) p.set('unread', 'true');
      if (filters.flagged) p.set('flagged', 'true');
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
        if (!cached) throw e;
        markServingCache(true);
        return cached;
      }
    },
    getNextPageParam: (last) => (last.has_more ? last.page + 1 : undefined),
    enabled: accountId > 0 || accountId === UNIFIED,
  });
}

export const useMessage = (accountId: number, folder: string, uid: number | undefined) =>
  useQuery({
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
