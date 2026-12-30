import { memo, useEffect, useLayoutEffect, useMemo, useRef, useState, type RefObject } from 'react';
import { Box, Group, Loader, Menu, Portal, Skeleton, Stack, Text, TextInput, Kbd } from '@mantine/core';
import { useDebouncedCallback, useHotkeys } from '@mantine/hooks';
import {
  IconArchive,
  IconArrowsMove,
  IconCheck,
  IconInbox,
  IconMail,
  IconMailOpened,
  IconPaperclip,
  IconSearch,
  IconStar,
  IconStarFilled,
  IconTrash,
  IconWash,
  IconX,
  IconAlertCircle,
  IconClock,
  IconTag,
  IconRefresh,
} from '@tabler/icons-react';
import { useNavigate, useSearchParams } from 'react-router';
import { api, type Folder, type Identity, type MailAction, type Summary } from '../lib/api';
import { addrLabel, encodeFolder, listDate } from '../lib/format';
import { useConfirmDelete } from '../lib/confirmDelete';
import { canEmpty, useFolderActions, useMarkInboxesRead, useMarkTabRead } from '../components/FolderActions';
import { InboxTabs, openCleanUp, openMoveSender, useTabCounts } from '../components/InboxTabs';
import { categoryLabel, currentTab, type Tab } from '../lib/inbox';
import { ListMotion } from '../components/ListMotion';
import { folderLabel } from '../components/Shell';
import { endMailDrag, startMailDrag } from '../lib/mailDrag';
import { searchAllMail } from '../components/CommandPalette';
import { UNIFIED, keys, useAccounts, useIdentities, useMailAction, useMessages, usePrefs, type MessageFilters } from '../hooks/data';
import { useQuery, useQueryClient } from '@tanstack/react-query';
import { notifications } from '@mantine/notifications';
import { ContextMenu, useContextMenu } from '../components/ContextMenu';
import { SnoozeSheet } from '../components/Snooze';
import { whenLabel } from '../components/Compose';
import { Avatar, Chip, Circle, EmptyState, monogram } from '../components/ui';
import { useAppName } from '../lib/brand';

const SWIPE_ACTION = 88;
/** Fired by the Inbox tab when the inbox is already open. */
export const SCROLL_TOP_EVENT = 'pm-scroll-top';
const savedScroll = new Map<string, number>();
const MOD_KEY = typeof navigator !== 'undefined' && /Mac|iPhone|iPad|iPod/i.test(navigator.platform || navigator.userAgent) ? '⌘' : 'Ctrl';

export function useFilters(): MessageFilters {
  const [params] = useSearchParams();
  return useMemo(
    () => ({
      q: params.get('q') || undefined,
      to: params.get('to') || undefined,
      unread: params.get('unread') === '1' || undefined,
      flagged: params.get('flagged') === '1' || undefined,
    }),
    [params],
  );
}

export function SearchField({ autoFocus }: { autoFocus?: boolean }) {
  const [params, setParams] = useSearchParams();
  const [value, setValue] = useState(params.get('q') || '');
  const ref = useRef<HTMLInputElement>(null);
  useEffect(() => setValue(params.get('q') || ''), [params]);
  useEffect(() => {
    if (autoFocus) ref.current?.focus();
  }, [autoFocus]);
  const apply = useDebouncedCallback((v: string) => {
    const p = new URLSearchParams(params);
    v.trim() ? p.set('q', v.trim()) : p.delete('q');
    setParams(p, { replace: true });
  }, 400);
  return (
    <TextInput
      ref={ref}
      className="pm-search"
      value={value}
      onChange={(e) => {
        setValue(e.currentTarget.value);
        apply(e.currentTarget.value);
      }}
      placeholder="Search"
      leftSection={<IconSearch size={18} stroke={1.75} />}
      rightSection={
        value ? (
          <IconX
            size={16}
            style={{ cursor: 'pointer' }}
            onClick={() => {
              setValue('');
              apply('');
            }}
          />
        ) : null
      }
      type="search"
      enterKeyHint="search"
      aria-label="Search mail"
    />
  );
}

export function MessageList({
  accountId,
  folder,
  folderInfo,
  selectedUid,
  header,
  sections = false,
}: {
  accountId: number;
  folder: string;
  folderInfo?: Folder;
  selectedUid?: number;
  header: (ctx: {
    /** Missing when the server only looked at part of the mail. */
    total: number | undefined;
    unread: number;
    loading: boolean;
    selecting: boolean;
    refresh: () => void;
    refreshing: boolean;
    /** Missing when there is nothing unread, or the list shows only part of the folder. */
    markAllRead?: () => void;
  }) => React.ReactNode;
  /** Phone layout: messages grouped by day in large cards, filters live in the tab bar. */
  sections?: boolean;
}) {
  const appName = useAppName();
  const navigate = useNavigate();
  const [params, setParams] = useSearchParams();
  const { data: prefs } = usePrefs();
  const inbox = accountId === UNIFIED || folderInfo?.special === 'inbox' || folder.toUpperCase() === 'INBOX';
  const tab = currentTab(prefs, inbox, params);
  const category = tab && tab !== 'all' ? tab : undefined;
  const urlFilters = useFilters();
  const filters = useMemo(() => (category ? { ...urlFilters, category } : urlFilters), [urlFilters, category]);
  const { data: tabCounts } = useTabCounts(accountId, !!tab);
  const { data, isLoading, isError, error, fetchNextPage, hasNextPage, isFetchingNextPage, refetch, isFetching } = useMessages(accountId, folder, filters);
  const { data: identities } = useIdentities();
  const action = useMailAction(accountId, folder);
  const qc = useQueryClient();
  const confirmDelete = useConfirmDelete();
  const folderActions = useFolderActions(accountId);
  const markInboxesRead = useMarkInboxesRead();
  const markTabRead = useMarkTabRead();
  const { data: accounts = [] } = useAccounts();
  const canWrite = accounts.find((a) => a.id === accountId)?.can_write !== false;
  const [selected, setSelected] = useState<Set<string>>(new Set());
  const ctx = useContextMenu();
  const [ctxMsg, setCtxMsg] = useState<Summary | null>(null);
  const anchor = useRef<string | null>(null);
  const scrollRef = useRef<HTMLDivElement>(null);
  const [refreshing, setRefreshing] = useState(false);
  // Hide broken sync stubs (Unknown / no subject / date=0 → "January 1970").
  const messages: Summary[] = useMemo(
    () =>
      (data?.pages.flatMap((p) => p.messages) ?? []).filter(
        (m) => m.date > 0 || m.from?.address || (m.subject && m.subject.trim()),
      ),
    [data],
  );
  const partial = !!data?.pages.some((p) => p.partial);
  const total = partial ? undefined : (data?.pages[0]?.total ?? 0);
  // when part of the mail had nothing for this tab, going on is the reader's decision
  const dry = partial && !!hasNextPage && !data?.pages.at(-1)?.messages.length;
  const unified = accountId === UNIFIED;
  // UIDs repeat between accounts, so the unified inbox needs the account in the key.
  const keyOf = (m: Summary) => (unified ? `${m.account_id}-${m.uid}` : String(m.uid));
  const picked = () => messages.filter((m) => selected.has(keyOf(m)));
  const isTrash = folderInfo?.special === 'trash';
  const { data: labels = [] } = useQuery({
    queryKey: ['labels'],
    queryFn: () => api.get<{ id: number; name: string; color: string; keyword: string }[]>('/labels'),
  });

  useEffect(() => {
    setSelected(new Set());
    anchor.current = null;
  }, [accountId, folder, params]);

  const sentinel = useRef<HTMLDivElement>(null);
  useEffect(() => {
    const el = sentinel.current;
    if (!el) return;
    const io = new IntersectionObserver((e) => e[0].isIntersecting && hasNextPage && !dry && !isFetchingNextPage && fetchNextPage(), { rootMargin: '400px' });
    io.observe(el);
    return () => io.disconnect();
  }, [hasNextPage, isFetchingNextPage, fetchNextPage, dry]);

  // Opening a message on a phone unmounts the list: come back to where you were.
  const listKey = `${accountId}|${folder}|${params}`;
  const shownKey = useRef<string | null>(null);
  useLayoutEffect(() => {
    const el = scrollRef.current;
    if (!el || messages.length === 0 || shownKey.current === listKey) return;
    el.scrollTop = (shownKey.current === null && savedScroll.get(listKey)) || 0;
    savedScroll.delete(listKey);
    shownKey.current = listKey;
  }, [listKey, messages.length]);
  useEffect(() => {
    const toTop = () => scrollRef.current?.scrollTo({ top: 0, behavior: 'smooth' });
    window.addEventListener(SCROLL_TOP_EVENT, toTop);
    return () => window.removeEventListener(SCROLL_TOP_EVENT, toTop);
  }, []);

  const toggle = (uid: string) =>
    setSelected((s) => {
      const n = new Set(s);
      n.has(uid) ? n.delete(uid) : n.add(uid);
      return n;
    });

  const selectRange = (uid: string) => {
    const ids = messages.map(keyOf);
    const end = ids.indexOf(uid);
    const start = anchor.current != null ? ids.indexOf(anchor.current) : end;
    if (start < 0 || end < 0) {
      setSelected(new Set([uid]));
      anchor.current = uid;
      return;
    }
    const [lo, hi] = start < end ? [start, end] : [end, start];
    setSelected(new Set(ids.slice(lo, hi + 1)));
  };

  const setFilter = (k: 'unread' | 'flagged' | null) => {
    const p = new URLSearchParams(params);
    p.delete('unread');
    p.delete('flagged');
    if (k) p.set(k, '1');
    setParams(p, { replace: true });
  };

  const open = (m: Summary) => {
    if (sections && scrollRef.current) savedScroll.set(listKey, scrollRef.current.scrollTop);
    navigate(
      unified
        ? `/mail/all/INBOX/${m.account_id}-${m.uid}${params.toString() ? `?${params}` : ''}`
        : `/mail/${accountId}/${encodeFolder(folder)}/${m.uid}${params.toString() ? `?${params}` : ''}`,
    );
  };
  const [snoozeOpen, setSnoozeOpen] = useState(false);

  /** Runs an action, splitting by account in the unified inbox. */
  const byAccount = (list: Summary[]) => {
    const out = new Map<number, number[]>();
    for (const m of list) {
      const acc = unified ? m.account_id! : accountId;
      out.set(acc, [...(out.get(acc) ?? []), m.uid]);
    }
    return [...out];
  };
  const runOn = async (list: Summary[], a: MailAction, to?: string) => {
    if (!unified)
      return action.mutateAsync({ uids: list.map((m) => m.uid), action: a, to }).then(
        () => true,
        () => false, // the mutation already told the user
      );
    let ok = true;
    try {
      await Promise.all(byAccount(list).map(([acc, uids]) => api.post(`/accounts/${acc}/actions`, { folder: 'INBOX', uids, action: a, to })));
    } catch (e) {
      ok = false;
      notifications.show({ color: 'red', title: 'Action failed', message: (e as Error).message });
    }
    qc.invalidateQueries({ queryKey: ['messages'] });
    qc.invalidateQueries({ queryKey: ['folders'] });
    return ok;
  };

  const pick = (m: Summary) => {
    toggle(keyOf(m));
    anchor.current = keyOf(m);
  };

  const onRowClick = (m: Summary, e: React.MouseEvent) => {
    if (e.shiftKey) {
      e.preventDefault();
      selectRange(keyOf(m));
      return;
    }
    if (e.metaKey || e.ctrlKey) {
      e.preventDefault();
      pick(m);
      return;
    }
    if (selected.size > 0) {
      pick(m);
      return;
    }
    anchor.current = keyOf(m);
    open(m);
  };

  const doAction = (list: Summary[], a: MailAction) => {
    if (!list.length) return;
    const go = () => runOn(list, a);
    if (a === 'delete') confirmDelete({ count: list.length, forever: isTrash, onConfirm: go });
    else go();
  };

  const bulk = (a: MailAction) => {
    const list = picked();
    if (!list.length) return;
    const go = () => {
      runOn(list, a);
      setSelected(new Set());
    };
    if (a === 'delete') confirmDelete({ count: list.length, forever: isTrash, onConfirm: go });
    else go();
  };

  const openCtx = (m: Summary, e: React.MouseEvent) => {
    setCtxMsg(m);
    ctx.open(e);
  };

  const senderOf = (m: Summary) => ({ account_id: unified ? m.account_id! : accountId, address: m.from!.address, name: m.from!.name });

  const ctxAction = (a: MailAction) => {
    if (!ctxMsg) return;
    ctx.close();
    doAction([ctxMsg], a);
  };

  const selectAll = () => setSelected(new Set(messages.map(keyOf)));

  useHotkeys([
    [
      'mod+A',
      (e) => {
        e.preventDefault();
        selectAll();
      },
    ],
    [
      'Escape',
      () => {
        if (selected.size) setSelected(new Set());
        else if (ctx.opened) ctx.close();
      },
    ],
    ['Delete', () => selected.size && bulk('delete')],
    ['Backspace', () => selected.size && bulk('delete')],
    ['e', () => selected.size && bulk('archive')],
    ['s', () => selected.size && bulk('flag')],
    ['u', () => selected.size && bulk('unread')],
    ['shift+U', () => selected.size && bulk('read')],
  ]);

  const snoozeSelected = async (until: Date) => {
    setSnoozeOpen(false);
    try {
      await Promise.all(byAccount(picked()).map(([acc, uids]) => api.post(`/accounts/${acc}/snooze`, { folder: unified ? 'INBOX' : folder, uids, until: Math.floor(until.getTime() / 1000) })));
      notifications.show({ icon: <IconClock size={16} />, message: `Snoozed until ${whenLabel(until)}` });
    } catch (e) {
      notifications.show({ message: (e as Error).message });
    }
    setSelected(new Set());
    qc.invalidateQueries({ queryKey: ['messages'] });
  };
  /** Drags the selection, or just this row when it isn't selected. */
  const onRowDrag = (m: Summary, e: React.DragEvent) => {
    const list = selected.has(keyOf(m)) ? picked() : [m];
    const owners = new Set(list.map((x) => (unified ? x.account_id! : accountId)));
    startMailDrag(e, list.length, {
      // several accounts at once have no common folder to go to
      accountId: owners.size === 1 ? [...owners][0] : -1,
      folder: unified ? 'INBOX' : folder,
      drop: (target) => {
        const moved = target.special === 'trash' ? runOn(list, 'delete') : target.special === 'junk' ? runOn(list, 'spam') : runOn(list, 'move', target.path);
        void moved.then((ok) => ok && notifications.show({ message: `Moved ${list.length === 1 ? '1 message' : `${list.length} messages`} to ${folderLabel(target)}`, autoClose: 2000 }));
        setSelected(new Set());
        if (selectedUid && list.some((x) => x.uid === selectedUid)) navigate(`/mail/${accountId}/${encodeFolder(folder)}${params.toString() ? `?${params}` : ''}`);
      },
    });
  };
  const anyFilter = !!(filters.q || filters.to || filters.unread || filters.flagged);

  const refreshMail = async () => {
    if (refreshing) return;
    setRefreshing(true);
    try {
      const qs = folder ? `?folder=${encodeURIComponent(folder)}` : '';
      await api.post(`/accounts/${accountId}/sync${qs}`);
      await Promise.all([
        refetch(),
        qc.invalidateQueries({ queryKey: keys.folders(accountId) }),
        qc.invalidateQueries({ queryKey: ['folders'] }),
        qc.invalidateQueries({ queryKey: ['sync'] }),
      ]);
    } catch (e) {
      notifications.show({ message: (e as Error).message || 'Could not refresh' });
    } finally {
      setRefreshing(false);
    }
  };

  const unread = category ? (tabCounts?.unread[category] ?? 0) : (folderInfo?.unread ?? 0);
  const hasUnread = category ? unread > 0 : unified ? messages.some((m) => !m.seen) : !!folderInfo?.unread;
  const markAllRead =
    !hasUnread || !canWrite || filters.q || filters.to || filters.flagged
      ? undefined
      : () => (category ? markTabRead(unified ? undefined : accountId, category, categoryLabel(category)) : unified ? markInboxesRead(accounts) : folderActions.markRead(folderInfo!));

  const listHeader = header({
    total,
    unread,
    loading: isLoading,
    selecting: false,
    refresh: () => void refreshMail(),
    refreshing: refreshing || (isFetching && !isFetchingNextPage),
    markAllRead,
  });

  const setTab = (t: Tab) => {
    const p = new URLSearchParams(params);
    t === 'people' ? p.delete('tab') : p.set('tab', t);
    setParams(p, { replace: true });
  };

  const filterBar = (
        <>
        {tab && <InboxTabs tab={tab} counts={tabCounts} onPick={setTab} />}
        <div className="pm-hscroll" style={{ marginTop: 8 }}>
          <Chip active={!filters.unread && !filters.flagged} onClick={() => setFilter(null)}>
            All
          </Chip>
          <Chip active={!!filters.unread} onClick={() => setFilter('unread')}>
            Unread{!category && folderInfo?.unread ? <span className="pm-num">{folderInfo.unread}</span> : null}
          </Chip>
          <Chip active={!!filters.flagged} onClick={() => setFilter('flagged')}>
            Starred
          </Chip>
          {canEmpty(folderInfo) && canWrite && !anyFilter && messages.length > 0 && (
            <Chip active={false} onClick={() => folderActions.empty(folderInfo!)}>
              <IconTrash size={14} stroke={1.75} /> Empty {folderLabel(folderInfo!)}
            </Chip>
          )}
          {filters.q && (
            <Chip active={false} onClick={() => searchAllMail(filters.q!)}>
              Search all folders
            </Chip>
          )}
          {filters.to && (
            <Chip
              active
              onClick={() => {
                const p = new URLSearchParams(params);
                p.delete('to');
                setParams(p);
              }}
            >
              {filters.to} <IconX size={14} />
            </Chip>
          )}
        </div>
        </>
  );

  // Rows are memoized, so they get one stable object that always calls the latest handlers.
  const latest = useRef<RowHandlers>(null!);
  latest.current = { click: onRowClick, toggle: pick, action: (m, a) => doAction([m], a), context: openCtx, drag: onRowDrag };
  const [rowHandlers] = useState<RowHandlers>(() => ({
    click: (m, e) => latest.current.click(m, e),
    toggle: (m) => latest.current.toggle(m),
    action: (m, a) => latest.current.action(m, a),
    context: (m, e) => latest.current.context(m, e),
    drag: (m, e) => latest.current.drag(m, e),
  }));

  return (
    <Stack gap={0} h="100%" style={{ minHeight: 0 }}>
      {sections && selected.size > 0 && (
        <Portal>
          <div className="pm-select-top" role="toolbar" aria-label="Selection">
            <button type="button" className="pm-glass-btn" onClick={() => setSelected(new Set())} aria-label="Clear selection">
              <IconX size={20} />
            </button>
            <Text fw={600} className="pm-num" style={{ flex: 1 }}>
              {selected.size} selected
            </Text>
            <button type="button" className="pm-glass-btn pm-select-all" onClick={selectAll}>
              Select all
            </button>
          </div>
          <div className="pm-tabbar2 pm-select-dock" role="toolbar" aria-label="Actions">
            {(
              [
                ['Read', IconMailOpened, () => bulk('read')],
                ['Star', IconStar, () => bulk('flag')],
                ['Archive', IconArchive, () => bulk('archive')],
                ['Snooze', IconClock, () => setSnoozeOpen(true)],
                ['Delete', IconTrash, () => bulk('delete')],
              ] as const
            ).map(([label, Icon, go]) => (
              <button key={label} type="button" className="pm-tab" onClick={go}>
                <Icon size={22} stroke={1.6} />
                {label}
              </button>
            ))}
          </div>
        </Portal>
      )}
      {!sections && (
      <Box px={{ base: 16, md: 12 }} pt={{ base: 4, md: 12 }} pb={8}>
        {selected.size > 0 ? (
          <Group justify="space-between" wrap="nowrap" h={48} className="pm-rise">
            <Group gap={8} wrap="nowrap">
              <Circle label="Clear selection" onClick={() => setSelected(new Set())}>
                <IconX size={18} />
              </Circle>
              <Text fw={600} className="pm-num">
                {selected.size} selected
              </Text>
            </Group>
            <Group gap={8} wrap="nowrap">
              <Circle label="Mark read" onClick={() => bulk('read')}>
                <IconMailOpened size={18} stroke={1.75} />
              </Circle>
              <Circle label="Star" onClick={() => bulk('flag')}>
                <IconStar size={18} stroke={1.75} />
              </Circle>
              <Circle label="Archive" onClick={() => bulk('archive')}>
                <IconArchive size={18} stroke={1.75} />
              </Circle>
              <Circle label="Snooze" onClick={() => setSnoozeOpen(true)}>
                <IconClock size={18} stroke={1.75} />
              </Circle>
              <Menu position="bottom-end" width={220}>
                <Menu.Target>
                  <span>
                    <Circle label="Label">
                      <IconTag size={18} stroke={1.75} />
                    </Circle>
                  </span>
                </Menu.Target>
                <Menu.Dropdown>
                  <Menu.Label>Apply label</Menu.Label>
                  {labels.map((l) => (
                    <Menu.Item
                      key={l.id}
                      onClick={async () => {
                        try {
                          await Promise.all(
                            byAccount(picked()).map(([acc, uids]) => api.post(`/accounts/${acc}/labels/apply`, { folder, uids, label_id: l.id, op: 'add' })),
                          );
                          notifications.show({ message: `Labeled ${selected.size} as ${l.name}` });
                        } catch (e) {
                          notifications.show({ message: (e as Error).message });
                        }
                      }}
                    >
                      {l.name}
                    </Menu.Item>
                  ))}
                  {labels.length === 0 && <Menu.Item disabled>No labels yet</Menu.Item>}
                </Menu.Dropdown>
              </Menu>
              <Circle label={isTrash ? 'Delete forever' : 'Delete'} onClick={() => bulk('delete')} primary>
                <IconTrash size={18} stroke={1.75} />
              </Circle>
            </Group>
          </Group>
        ) : (
          listHeader
        )}
        {filterBar}
      </Box>
      )}

      <Box
        ref={scrollRef}
        className="pm-scroll pm-list-scroll"
        px={{ base: 4, md: 0 }}
        style={{ flex: 1, minHeight: 0 }}
      >
        <PullToRefresh scroller={scrollRef} refreshing={refreshing} onRefresh={refreshMail} />
        {sections && (
          <Box px={12} pb={14}>
            {listHeader}
            {filterBar}
          </Box>
        )}
        {isLoading &&
          messages.length === 0 &&
          Array.from({ length: 8 }).map((_, i) => (
            <Group key={i} wrap="nowrap" gap={12} px={16} py={14} align="center">
              <Skeleton circle height={40} />
              <Stack gap={8} style={{ flex: 1 }}>
                <Skeleton height={12} width="45%" />
                <Skeleton height={10} width="85%" />
              </Stack>
            </Group>
          ))}

        {isError && messages.length > 0 && (
          <div className="pm-list-error" role="alert">
            <IconAlertCircle size={15} stroke={1.8} />
            <span>Couldn't refresh · {(error as Error).message}</span>
            <button type="button" onClick={() => refetch()}>
              Retry
            </button>
          </div>
        )}

        {isError && messages.length === 0 && (
          <EmptyState
            icon={<IconAlertCircle size={28} stroke={1.75} />}
            title={typeof navigator !== 'undefined' && !navigator.onLine ? 'Not saved offline' : "Couldn't load mail"}
            text={
              (error as Error).message ||
              (typeof navigator !== 'undefined' && !navigator.onLine
                ? `Open this mailbox online once so ${appName} can keep a copy on this device.`
                : 'Something went wrong loading this mailbox.')
            }
            action={
              typeof navigator !== 'undefined' && !navigator.onLine ? undefined : (
                <button className="pm-chip" onClick={() => refetch()}>
                  Try again
                </button>
              )
            }
          />
        )}

        {!isLoading && !isError && messages.length === 0 && (
          <EmptyState
            icon={anyFilter ? <IconSearch size={28} stroke={1.75} /> : <IconInbox size={28} stroke={1.75} />}
            title={anyFilter ? 'Nothing matches' : dry ? 'Nothing here lately' : category && category !== 'people' ? `No ${categoryLabel(category).toLowerCase()}` : 'All caught up'}
            text={anyFilter ? 'Try another search or filter.' : 'New mail appears here the moment it arrives.'}
          />
        )}

        {messages.length > 0 && (
          <ListMotion className={sections ? 'pm-mail-groups pm-mail-groups-mobile' : 'pm-mail-groups'} list={listKey} ids={messages.map(keyOf).join()}>
            {groupByDay(messages).map(([label, list]) => (
              <div key={label} className="pm-mail-group">
                <div className="pm-day" data-row={`day ${label}`}>{label}</div>
                <div className={sections ? 'pm-mail-stack' : 'pm-mail-rows'}>
                  {list.map((m) => (
                    <Row
                      key={keyOf(m)}
                      id={keyOf(m)}
                      big={sections}
                      m={m}
                      active={m.uid === selectedUid}
                      selected={selected.has(keyOf(m))}
                      identities={identities}
                      isTrash={isTrash}
                      on={rowHandlers}
                    />
                  ))}
                </div>
              </div>
            ))}
          </ListMotion>
        )}
        <div ref={sentinel} />
        {dry && !isFetchingNextPage && (
          <Group justify="center" p="md">
            <Chip onClick={() => void fetchNextPage()}>Look further back</Chip>
          </Group>
        )}
        {isFetchingNextPage && (
          <Group justify="center" p="md">
            <Loader size="sm" color="gray" />
          </Group>
        )}
        <Box h={{ base: 'calc(72px + max(8px, var(--pm-safe-bottom)))', md: 16 }} />
      </Box>
      <SnoozeSheet opened={snoozeOpen} onClose={() => setSnoozeOpen(false)} onPick={snoozeSelected} />
      <ContextMenu opened={ctx.opened} onChange={ctx.setOpened} pos={ctx.pos} width={220}>
        {sections && (
          <Menu.Item
            leftSection={<IconCheck size={16} stroke={1.75} />}
            onClick={() => {
              ctx.close();
              if (ctxMsg) pick(ctxMsg);
            }}
          >
            Select
          </Menu.Item>
        )}
        <Menu.Item
          leftSection={ctxMsg?.seen ? <IconMail size={16} stroke={1.75} /> : <IconMailOpened size={16} stroke={1.75} />}
          rightSection={<Kbd size="xs">U</Kbd>}
          onClick={() => ctxAction(ctxMsg?.seen ? 'unread' : 'read')}
        >
          {ctxMsg?.seen ? 'Mark unread' : 'Mark read'}
        </Menu.Item>
        <Menu.Item
          leftSection={ctxMsg?.flagged ? <IconStarFilled size={16} /> : <IconStar size={16} stroke={1.75} />}
          rightSection={<Kbd size="xs">S</Kbd>}
          onClick={() => ctxAction(ctxMsg?.flagged ? 'unflag' : 'flag')}
        >
          {ctxMsg?.flagged ? 'Unstar' : 'Star'}
        </Menu.Item>
        <Menu.Item leftSection={<IconArchive size={16} stroke={1.75} />} rightSection={<Kbd size="xs">E</Kbd>} onClick={() => ctxAction('archive')}>
          Archive
        </Menu.Item>
        <Menu.Item
          leftSection={<IconClock size={16} stroke={1.75} />}
          onClick={() => {
            if (!ctxMsg) return;
            setSelected(new Set([keyOf(ctxMsg)]));
            anchor.current = keyOf(ctxMsg);
            ctx.close();
            setSnoozeOpen(true);
          }}
        >
          Snooze…
        </Menu.Item>
        {ctxMsg?.from?.address && (
          <>
            {inbox && prefs?.inbox_tabs !== false && (
              <Menu.Item
                leftSection={<IconArrowsMove size={16} stroke={1.75} />}
                onClick={() => {
                  ctx.close();
                  openMoveSender(senderOf(ctxMsg), ctxMsg.category);
                }}
              >
                Move sender…
              </Menu.Item>
            )}
            {canWrite && (
              <Menu.Item
                leftSection={<IconWash size={16} stroke={1.75} />}
                onClick={() => {
                  ctx.close();
                  openCleanUp([senderOf(ctxMsg)]);
                }}
              >
                Clean up this sender…
              </Menu.Item>
            )}
          </>
        )}
        <Menu.Divider />
        <Menu.Item
          color="red"
          leftSection={<IconTrash size={16} stroke={1.75} />}
          rightSection={<Kbd size="xs">Del</Kbd>}
          onClick={() => ctxAction('delete')}
        >
          {isTrash ? 'Delete forever' : 'Delete'}
        </Menu.Item>
        <Menu.Divider />
        <Menu.Item
          leftSection={<IconMailOpened size={16} stroke={1.75} />}
          rightSection={<Kbd size="xs">{MOD_KEY}+A</Kbd>}
          onClick={() => {
            ctx.close();
            selectAll();
          }}
        >
          Select all
        </Menu.Item>
      </ContextMenu>
    </Stack>
  );
}

/** Apple Mail-style buckets: Today → Yesterday → This Week → Last Week → This Month → month name. */
function groupByDay(list: Summary[]): [string, Summary[]][] {
  const out = new Map<string, Summary[]>();
  const now = new Date();
  const startOf = (d: Date) => new Date(d.getFullYear(), d.getMonth(), d.getDate()).getTime();
  const today = startOf(now);
  const dayMs = 86400000;
  const dow = now.getDay(); // 0 Sun
  const weekStart = today - ((dow + 6) % 7) * dayMs; // Monday-start week
  const lastWeekStart = weekStart - 7 * dayMs;
  const monthStart = startOf(new Date(now.getFullYear(), now.getMonth(), 1));
  for (const m of list) {
    if (!m.date) continue; // stubs filtered upstream; skip if any slip through
    const d = new Date(m.date * 1000);
    const day = startOf(d);
    let label: string;
    if (day === today) label = 'Today';
    else if (day === today - dayMs) label = 'Yesterday';
    else if (day >= weekStart) label = 'This Week';
    else if (day >= lastWeekStart) label = 'Last Week';
    else if (day >= monthStart) label = 'This Month';
    else {
      label = d.toLocaleDateString(undefined, {
        month: 'long',
        ...(d.getFullYear() !== now.getFullYear() ? { year: 'numeric' } : {}),
      });
    }
    if (!out.has(label)) out.set(label, []);
    out.get(label)!.push(m);
  }
  return [...out.entries()];
}

interface RowHandlers {
  click: (m: Summary, e: React.MouseEvent) => void;
  toggle: (m: Summary) => void;
  action: (m: Summary, a: MailAction) => void;
  context: (m: Summary, e: React.MouseEvent) => void;
  drag: (m: Summary, e: React.DragEvent) => void;
}

const PULL_READY = 64;

/**
 * Pull down at the very top to refresh. Keeps its own state so a pull never re-renders the
 * list, and only claims the gesture when it starts at the top and moves down: everything
 * else stays a native scroll.
 */
function PullToRefresh({ scroller, refreshing, onRefresh }: { scroller: RefObject<HTMLDivElement | null>; refreshing: boolean; onRefresh: () => void }) {
  const [dy, setDy] = useState(0);
  const latest = useRef({ refreshing, onRefresh });
  latest.current = { refreshing, onRefresh };
  useEffect(() => {
    const el = scroller.current;
    if (!el) return;
    let start: { x: number; y: number } | null = null;
    let pulling = false;
    let dist = 0;
    const reset = () => {
      start = null;
      pulling = false;
      dist = 0;
      setDy(0);
    };
    const onStart = (e: TouchEvent) => {
      if (e.touches.length !== 1) return reset();
      if (el.scrollTop > 0 || latest.current.refreshing) return;
      start = { x: e.touches[0].clientX, y: e.touches[0].clientY };
    };
    const onMove = (e: TouchEvent) => {
      if (!start) return;
      const x = e.touches[0].clientX - start.x;
      const y = e.touches[0].clientY - start.y;
      if (!pulling) {
        if (x === 0 && y === 0) return;
        if (y <= 0 || Math.abs(x) > y || el.scrollTop > 0 || !e.cancelable) {
          start = null;
          return;
        }
        pulling = true;
      }
      if (e.cancelable) e.preventDefault();
      dist = Math.min(96, Math.max(0, (y - 12) * 0.45));
      setDy(dist);
    };
    const onEnd = () => {
      if (pulling && dist >= PULL_READY) latest.current.onRefresh();
      if (start) reset();
    };
    el.addEventListener('touchstart', onStart, { passive: true });
    el.addEventListener('touchmove', onMove, { passive: false });
    el.addEventListener('touchend', onEnd);
    el.addEventListener('touchcancel', reset);
    return () => {
      el.removeEventListener('touchstart', onStart);
      el.removeEventListener('touchmove', onMove);
      el.removeEventListener('touchend', onEnd);
      el.removeEventListener('touchcancel', reset);
    };
  }, [scroller]);
  const ready = dy >= PULL_READY;
  return (
    <div className="pm-pull" style={{ height: refreshing ? 44 : dy }} aria-hidden>
      {(dy > 8 || refreshing) && (
        <span className="pm-pull-inner" data-ready={ready || refreshing || undefined}>
          {refreshing ? <Loader size={16} color="gray" /> : <IconRefresh size={18} stroke={1.75} />}
          <span>{refreshing ? 'Checking mail…' : ready ? 'Release to refresh' : 'Pull to refresh'}</span>
        </span>
      )}
    </div>
  );
}

const Row = memo(function Row({
  id,
  big,
  m,
  active,
  selected,
  identities,
  isTrash,
  on,
}: {
  big?: boolean;
  m: Summary;
  active: boolean;
  selected: boolean;
  identities: Identity[] | undefined;
  isTrash: boolean;
  on: RowHandlers;
  /** Lets ListMotion follow the row. */
  id: string;
}) {
  const onToggle = () => on.toggle(m);
  const front = useRef<HTMLDivElement>(null);
  const drag = useRef<{ x: number; y: number; dx: number; axis: 'x' | 'y' | null } | null>(null);
  const skipClick = useRef(false);
  const [dx, setDx] = useState(0);
  const [dragging, setDragging] = useState(false);

  const snap = (to: number, action?: MailAction) => {
    const el = front.current;
    if (el) el.style.transition = 'transform 220ms var(--pm-ease)';
    setDx(to);
    window.setTimeout(() => {
      if (action) on.action(m, action);
      if (el) el.style.transition = '';
      setDx(0);
      setDragging(false);
    }, action ? 200 : 220);
  };

  const onPointerDown = (e: React.PointerEvent) => {
    if (e.button !== 0) return;
    // Swipe actions are for touch; mouse drag steals clicks on desktop.
    if (e.pointerType === 'mouse') return;
    skipClick.current = false; // a swipe that ended without a click must not eat this tap
    drag.current = { x: e.clientX, y: e.clientY, dx: 0, axis: null };
  };

  const onPointerMove = (e: React.PointerEvent) => {
    const d = drag.current;
    if (!d) return;
    const rawX = e.clientX - d.x;
    const rawY = e.clientY - d.y;
    if (!d.axis) {
      if (Math.abs(rawX) < 12 && Math.abs(rawY) < 12) return;
      // clearly sideways only: a slanted scroll must not archive or delete
      d.axis = Math.abs(rawX) > Math.abs(rawY) * 1.5 ? 'x' : 'y';
      if (d.axis === 'x') {
        skipClick.current = true;
        setDragging(true);
        (e.currentTarget as HTMLElement).setPointerCapture?.(e.pointerId);
      }
    }
    if (d.axis !== 'x') return;
    e.preventDefault();
    const next = Math.max(-SWIPE_ACTION * 1.35, Math.min(SWIPE_ACTION * 1.35, rawX));
    d.dx = next;
    setDx(next);
  };

  // the browser took the gesture over (a scroll): never archive or delete on that
  const onPointerCancel = () => {
    const swiping = drag.current?.axis === 'x';
    drag.current = null;
    if (swiping) snap(0);
  };

  const onPointerUp = () => {
    const d = drag.current;
    drag.current = null;
    if (!d || d.axis !== 'x') {
      setDragging(false);
      return;
    }
    if (d.dx >= SWIPE_ACTION) snap(SWIPE_ACTION * 1.2, 'archive');
    else if (d.dx <= -SWIPE_ACTION) snap(-SWIPE_ACTION * 1.2, 'delete');
    else snap(0);
  };

  const stop = (fn: () => void) => (e: React.MouseEvent) => {
    e.stopPropagation();
    fn();
  };

  const side = dx > 12 ? 'archive' : dx < -12 ? 'delete' : null;

  return (
    <div
      className="pm-swipe"
      data-row={id}
      data-side={side ?? undefined}
      data-dragging={dragging || undefined}
      onPointerDown={onPointerDown}
      onPointerMove={onPointerMove}
      onPointerUp={onPointerUp}
      onPointerCancel={onPointerCancel}
    >
      <div className="pm-swipe-bg pm-swipe-archive" aria-hidden>
        <IconArchive size={20} stroke={1.75} />
        <span>Archive</span>
      </div>
      <div className="pm-swipe-bg pm-swipe-delete" aria-hidden>
        <span>{isTrash ? 'Delete forever' : 'Delete'}</span>
        <IconTrash size={20} stroke={1.75} />
      </div>
      <div
        ref={front}
        draggable={!big}
        onDragStart={(e) => on.drag(m, e)}
        onDragEnd={endMailDrag}
        className="pm-row"
        data-active={active}
        data-selected={selected}
        style={{ transform: dx ? `translate3d(${dx}px,0,0)` : undefined }}
        onClick={(e) => {
          if (skipClick.current || Math.abs(dx) > 4) {
            skipClick.current = false;
            e.preventDefault();
            e.stopPropagation();
            return;
          }
          on.click(m, e);
        }}
        onContextMenu={(e) => on.context(m, e)}
        onKeyDown={(e) => {
          if (e.key === 'Enter') on.click(m, e as unknown as React.MouseEvent);
        }}
        role="button"
        tabIndex={0}
        aria-label={`${m.seen ? '' : 'Unread. '}${addrLabel(m.from)}: ${m.subject}`}
      >
        {!m.seen && <span className="pm-unread-dot" aria-hidden />}
        {m.seen && <span className="pm-unread-spacer" aria-hidden />}
        {big ? (
          <>
            <span onClick={stop(onToggle)} role="checkbox" aria-checked={selected} aria-label="Select" className="pm-avatar-wrap">
              <Avatar addr={m.from} selected={selected} size={44} />
              {m.identity && <BadgeMark identity={identities?.find((i) => i.id === m.identity!.identity_id)} address={m.identity.address} />}
            </span>
            <div className="pm-mob">
              <div className="pm-mob-top">
                <Text className="pm-mob-from" data-unread={!m.seen || undefined} truncate>
                  {addrLabel(m.from)}
                </Text>
                {(m.thread_count ?? 1) > 1 && <span className="pm-mob-count pm-num">{m.thread_count}</span>}
                <span className="pm-mob-meta">
                  {m.has_attachments && <IconPaperclip size={13} stroke={1.8} />}
                  {m.flagged && <IconStarFilled size={12} />}
                  <span className="pm-num">{listDate(m.date)}</span>
                </span>
              </div>
              <div className="pm-mob-subject" data-unread={!m.seen || undefined}>
                {m.subject || '(no subject)'}
              </div>
              {m.preview ? <div className="pm-mob-preview">{m.preview}</div> : null}
            </div>
          </>
        ) : (
          // Desktop: three-line row: sender/date, subject, two-line preview.
          <>
          <span onClick={stop(onToggle)} role="checkbox" aria-checked={selected} aria-label="Select" className="pm-avatar-wrap pm-crow-avatar">
            <Avatar addr={m.from} selected={selected} size={38} />
          </span>
          <div className="pm-crow">
            <div className="pm-crow-top">
              <span className="pm-crow-from" data-unread={!m.seen || undefined}>{addrLabel(m.from)}</span>
              {(m.thread_count ?? 1) > 1 && <span className="pm-crow-count pm-num">{m.thread_count}</span>}
              <span className="pm-crow-meta">
                {m.has_attachments && <IconPaperclip size={13} stroke={1.8} />}
                {m.flagged && <IconStarFilled size={12} className="pm-crow-flag" />}
                <span className="pm-num">{listDate(m.date)}</span>
              </span>
            </div>
            <div className="pm-crow-mid">
              <span className="pm-crow-subject" data-unread={!m.seen || undefined}>{m.subject || '(no subject)'}</span>
              {m.identity && isAlias(identities?.find((i) => i.id === m.identity!.identity_id), m.identity.address) && (
                <span className="pm-crow-to">{m.identity.address}</span>
              )}
            </div>
            {m.preview ? <div className="pm-crow-preview">{m.preview}</div> : null}
          </div>
          </>
        )}
      </div>
    </div>
  );
});

/** Only worth a label when mail arrived via an alias or catch-all, not the mailbox's own address. */
function isAlias(identity: Identity | undefined, address: string): boolean {
  // unknown identity (list not loaded yet): stay quiet rather than label every row
  if (!identity) return false;
  return identity.wildcard || identity.email.toLowerCase() !== address.toLowerCase();
}

function BadgeMark({ identity, address }: { identity: Identity | undefined; address: string }) {
  return (
    <span className="pm-avatar-badge" title={address} data-img={identity?.avatar ? 'true' : undefined}>
      {identity?.avatar ? <img src={`/api/identities/${identity.id}/avatar?v=${identity.avatar}`} alt="" /> : monogram(identity, address)}
    </span>
  );
}
