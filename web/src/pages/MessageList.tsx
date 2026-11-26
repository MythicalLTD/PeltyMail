import { useEffect, useMemo, useRef, useState } from 'react';
import { Box, Group, Loader, Menu, Skeleton, Stack, Text, TextInput, Kbd } from '@mantine/core';
import { useDebouncedCallback, useHotkeys } from '@mantine/hooks';
import {
  IconArchive,
  IconInbox,
  IconMail,
  IconMailOpened,
  IconPaperclip,
  IconSearch,
  IconStar,
  IconStarFilled,
  IconTrash,
  IconX,
  IconAlertCircle,
  IconClock,
} from '@tabler/icons-react';
import { useNavigate, useSearchParams } from 'react-router';
import { api, type Folder, type Identity, type MailAction, type Summary } from '../lib/api';
import { addrLabel, encodeFolder, listDate } from '../lib/format';
import { useConfirmDelete } from '../lib/confirmDelete';
import { UNIFIED, useIdentities, useMailAction, useMessages, type MessageFilters } from '../hooks/data';
import { useQueryClient } from '@tanstack/react-query';
import { notifications } from '@mantine/notifications';
import { SnoozeSheet } from '../components/Snooze';
import { whenLabel } from '../components/Compose';
import { Avatar, Chip, Circle, EmptyState, IdentityPill, monogram } from '../components/ui';

const SWIPE_ACTION = 88;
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
      placeholder="Search mail"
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
  header: (ctx: { total: number; loading: boolean; selecting: boolean }) => React.ReactNode;
  /** Phone layout: messages grouped by day in large cards, filters live in the tab bar. */
  sections?: boolean;
}) {
  const navigate = useNavigate();
  const [params, setParams] = useSearchParams();
  const filters = useFilters();
  const { data, isLoading, isError, error, fetchNextPage, hasNextPage, isFetchingNextPage, refetch } = useMessages(accountId, folder, filters);
  const { data: identities } = useIdentities();
  const action = useMailAction(accountId, folder);
  const qc = useQueryClient();
  const confirmDelete = useConfirmDelete();
  const [selected, setSelected] = useState<Set<number>>(new Set());
  const [ctxOpen, setCtxOpen] = useState(false);
  const [ctxMsg, setCtxMsg] = useState<Summary | null>(null);
  const [ctxPos, setCtxPos] = useState({ x: 0, y: 0 });
  const anchor = useRef<number | null>(null);
  const messages: Summary[] = useMemo(() => data?.pages.flatMap((p) => p.messages) ?? [], [data]);
  const total = data?.pages[0]?.total ?? 0;
  const isTrash = folderInfo?.special === 'trash';

  useEffect(() => {
    setSelected(new Set());
    anchor.current = null;
  }, [accountId, folder, params]);

  const sentinel = useRef<HTMLDivElement>(null);
  useEffect(() => {
    const el = sentinel.current;
    if (!el) return;
    const io = new IntersectionObserver((e) => e[0].isIntersecting && hasNextPage && !isFetchingNextPage && fetchNextPage(), { rootMargin: '400px' });
    io.observe(el);
    return () => io.disconnect();
  }, [hasNextPage, isFetchingNextPage, fetchNextPage]);

  const toggle = (uid: number) =>
    setSelected((s) => {
      const n = new Set(s);
      n.has(uid) ? n.delete(uid) : n.add(uid);
      return n;
    });

  const selectRange = (uid: number) => {
    const ids = messages.map((m) => m.uid);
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

  const unified = accountId === UNIFIED;
  const open = (m: Summary) =>
    navigate(
      unified
        ? `/mail/all/INBOX/${m.account_id}-${m.uid}${params.toString() ? `?${params}` : ''}`
        : `/mail/${accountId}/${encodeFolder(folder)}/${m.uid}${params.toString() ? `?${params}` : ''}`,
    );
  const [snoozeOpen, setSnoozeOpen] = useState(false);

  /** Runs an action, splitting by account in the unified inbox. */
  const runOn = async (uids: number[], a: MailAction) => {
    if (!unified) return action.mutate({ uids, action: a });
    const byAcc = new Map<number, number[]>();
    for (const m of messages.filter((x) => uids.includes(x.uid))) {
      byAcc.set(m.account_id!, [...(byAcc.get(m.account_id!) ?? []), m.uid]);
    }
    await Promise.all([...byAcc].map(([acc, list]) => api.post(`/accounts/${acc}/actions`, { folder: 'INBOX', uids: list, action: a })));
    qc.invalidateQueries({ queryKey: ['messages'] });
  };

  const onRowClick = (m: Summary, e: React.MouseEvent) => {
    if (e.shiftKey) {
      e.preventDefault();
      selectRange(m.uid);
      return;
    }
    if (e.metaKey || e.ctrlKey) {
      e.preventDefault();
      toggle(m.uid);
      anchor.current = m.uid;
      return;
    }
    if (selected.size > 0) {
      toggle(m.uid);
      anchor.current = m.uid;
      return;
    }
    anchor.current = m.uid;
    open(m);
  };

  const doAction = (uids: number[], a: MailAction) => {
    if (!uids.length) return;
    const go = () => runOn(uids, a);
    if (a === 'delete') confirmDelete({ count: uids.length, forever: isTrash, onConfirm: go });
    else go();
  };

  const bulk = (a: MailAction) => {
    const uids = [...selected];
    if (!uids.length) return;
    const go = () => {
      runOn(uids, a);
      setSelected(new Set());
    };
    if (a === 'delete') confirmDelete({ count: uids.length, forever: isTrash, onConfirm: go });
    else go();
  };

  const openCtx = (m: Summary, e: React.MouseEvent) => {
    e.preventDefault();
    setCtxPos({ x: e.clientX, y: e.clientY });
    setCtxMsg(m);
    setCtxOpen(true);
  };

  const ctxAction = (a: MailAction) => {
    if (!ctxMsg) return;
    setCtxOpen(false);
    doAction([ctxMsg.uid], a);
  };

  const selectAll = () => setSelected(new Set(messages.map((m) => m.uid)));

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
        else if (ctxOpen) setCtxOpen(false);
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
    const uids = [...selected];
    const byAcc = new Map<number, number[]>();
    for (const m of messages.filter((x) => uids.includes(x.uid))) {
      const acc = unified ? m.account_id! : accountId;
      byAcc.set(acc, [...(byAcc.get(acc) ?? []), m.uid]);
    }
    try {
      await Promise.all([...byAcc].map(([acc, list]) => api.post(`/accounts/${acc}/snooze`, { folder: unified ? 'INBOX' : folder, uids: list, until: Math.floor(until.getTime() / 1000) })));
      notifications.show({ icon: <IconClock size={16} />, message: `Snoozed until ${whenLabel(until)}` });
    } catch (e) {
      notifications.show({ message: (e as Error).message });
    }
    setSelected(new Set());
    qc.invalidateQueries({ queryKey: ['messages'] });
  };
  const anyFilter = !!(filters.q || filters.to || filters.unread || filters.flagged);

  return (
    <Stack gap={0} h="100%" style={{ minHeight: 0 }}>
      <Box px={{ base: 16, md: 20 }} pt={{ base: 4, md: 20 }} pb={12}>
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
              <Circle label={isTrash ? 'Delete forever' : 'Delete'} onClick={() => bulk('delete')} primary>
                <IconTrash size={18} stroke={1.75} />
              </Circle>
            </Group>
          </Group>
        ) : (
          header({ total, loading: isLoading, selecting: false })
        )}
        {(!sections || filters.to) && (
        <div className="pm-hscroll" style={{ marginTop: 12 }}>
          {!sections && (<>
          <Chip active={!filters.unread && !filters.flagged} onClick={() => setFilter(null)}>
            All
          </Chip>
          <Chip active={!!filters.unread} onClick={() => setFilter('unread')}>
            Unread{folderInfo?.unread ? <span className="pm-num">{folderInfo.unread}</span> : null}
          </Chip>
          <Chip active={!!filters.flagged} onClick={() => setFilter('flagged')}>
            Starred
          </Chip>
          </>)}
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
        )}
      </Box>

      <Box className="pm-scroll" px={{ base: 4, md: 8 }} style={{ flex: 1, minHeight: 0 }}>
        {isLoading &&
          Array.from({ length: 8 }).map((_, i) => (
            <Group key={i} wrap="nowrap" gap={12} px={16} py={14} align="center">
              <Skeleton circle height={40} />
              <Stack gap={8} style={{ flex: 1 }}>
                <Skeleton height={12} width="45%" />
                <Skeleton height={10} width="85%" />
              </Stack>
            </Group>
          ))}

        {isError && (
          <EmptyState
            icon={<IconAlertCircle size={28} stroke={1.75} />}
            title="Couldn't load mail"
            text={(error as Error).message}
            action={
              <button className="pm-chip" onClick={() => refetch()}>
                Try again
              </button>
            }
          />
        )}

        {!isLoading && !isError && messages.length === 0 && (
          <EmptyState
            icon={anyFilter ? <IconSearch size={28} stroke={1.75} /> : <IconInbox size={28} stroke={1.75} />}
            title={anyFilter ? 'Nothing matches' : 'All caught up'}
            text={anyFilter ? 'Try another search or filter.' : 'New mail appears here the moment it arrives.'}
          />
        )}

        {sections && messages.length > 0 && (
          <Stack gap={20} px={8}>
            {groupByDay(messages).map(([label, list]) => (
              <div key={label}>
                <div className="pm-day">{label}</div>
                <div className="pm-section">
                  {list.map((m) => (
                    <Row
                      key={m.uid}
                      big
                      m={m}
                      active={m.uid === selectedUid}
                      selected={selected.has(m.uid)}
                      identities={identities}
                      isTrash={isTrash}
                      onClick={(e) => onRowClick(m, e)}
                      onToggle={() => {
                        toggle(m.uid);
                        anchor.current = m.uid;
                      }}
                      onAction={(a) => doAction([m.uid], a)}
                      onContext={(e) => openCtx(m, e)}
                    />
                  ))}
                </div>
              </div>
            ))}
          </Stack>
        )}

        {!sections && messages.map((m) => (
          <Row
            key={m.uid}
            m={m}
            active={m.uid === selectedUid}
            selected={selected.has(m.uid)}
            identities={identities}
            isTrash={isTrash}
            onClick={(e) => onRowClick(m, e)}
            onToggle={() => {
              toggle(m.uid);
              anchor.current = m.uid;
            }}
            onAction={(a) => doAction([m.uid], a)}
            onContext={(e) => openCtx(m, e)}
          />
        ))}
        <div ref={sentinel} />
        {isFetchingNextPage && (
          <Group justify="center" p="md">
            <Loader size="sm" color="gray" />
          </Group>
        )}
        <Box h={{ base: 'calc(104px + var(--pm-safe-bottom))', md: 16 }} />
      </Box>
      <SnoozeSheet opened={snoozeOpen} onClose={() => setSnoozeOpen(false)} onPick={snoozeSelected} />
      <Menu
        opened={ctxOpen}
        onChange={setCtxOpen}
        position="bottom-start"
        offset={4}
        width={220}
        withinPortal
        middlewares={{ flip: true, shift: true }}
        transitionProps={{ duration: 0 }}
      >
        <Menu.Target>
          <div className="pm-ctx-anchor" style={{ left: ctxPos.x, top: ctxPos.y }} aria-hidden />
        </Menu.Target>
        <Menu.Dropdown>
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
              setSelected(new Set([ctxMsg.uid]));
              anchor.current = ctxMsg.uid;
              setCtxOpen(false);
              setSnoozeOpen(true);
            }}
          >
            Snooze…
          </Menu.Item>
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
              setCtxOpen(false);
              selectAll();
            }}
          >
            Select all
          </Menu.Item>
        </Menu.Dropdown>
      </Menu>
    </Stack>
  );
}

function groupByDay(list: Summary[]): [string, Summary[]][] {
  const out = new Map<string, Summary[]>();
  const now = new Date();
  const startOf = (d: Date) => new Date(d.getFullYear(), d.getMonth(), d.getDate()).getTime();
  const today = startOf(now);
  for (const m of list) {
    const d = new Date(m.date * 1000);
    const day = startOf(d);
    const label =
      day === today
        ? 'Today'
        : day === today - 86400000
          ? 'Yesterday'
          : d.toLocaleDateString(undefined, { day: 'numeric', month: 'long', ...(d.getFullYear() !== now.getFullYear() ? { year: 'numeric' } : {}) });
    if (!out.has(label)) out.set(label, []);
    out.get(label)!.push(m);
  }
  return [...out.entries()];
}

function Row({
  big,
  m,
  active,
  selected,
  identities,
  isTrash,
  onClick,
  onToggle,
  onAction,
  onContext,
}: {
  big?: boolean;
  m: Summary;
  active: boolean;
  selected: boolean;
  identities: Identity[] | undefined;
  isTrash: boolean;
  onClick: (e: React.MouseEvent) => void;
  onToggle: () => void;
  onAction: (a: MailAction) => void;
  onContext: (e: React.MouseEvent) => void;
}) {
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
      if (action) onAction(action);
      if (el) el.style.transition = '';
      setDx(0);
      setDragging(false);
    }, action ? 200 : 220);
  };

  const onPointerDown = (e: React.PointerEvent) => {
    if (e.button !== 0) return;
    drag.current = { x: e.clientX, y: e.clientY, dx: 0, axis: null };
  };

  const onPointerMove = (e: React.PointerEvent) => {
    const d = drag.current;
    if (!d) return;
    const rawX = e.clientX - d.x;
    const rawY = e.clientY - d.y;
    if (!d.axis) {
      if (Math.abs(rawX) < 8 && Math.abs(rawY) < 8) return;
      d.axis = Math.abs(rawX) > Math.abs(rawY) ? 'x' : 'y';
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
      data-side={side ?? undefined}
      data-dragging={dragging || undefined}
      onPointerDown={onPointerDown}
      onPointerMove={onPointerMove}
      onPointerUp={onPointerUp}
      onPointerCancel={onPointerUp}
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
          onClick(e);
        }}
        onContextMenu={onContext}
        onKeyDown={(e) => {
          if (e.key === 'Enter') onClick(e as unknown as React.MouseEvent);
        }}
        role="button"
        tabIndex={0}
        aria-label={`${m.seen ? '' : 'Unread. '}${addrLabel(m.from)}: ${m.subject}`}
      >
        <span onClick={stop(onToggle)} role="checkbox" aria-checked={selected} aria-label="Select" className="pm-avatar-wrap">
          <Avatar addr={m.from} selected={selected} size={big ? 56 : 40} />
          {big && m.identity && (
            <BadgeMark identity={identities?.find((i) => i.id === m.identity!.identity_id)} address={m.identity.address} />
          )}
        </span>
        <div style={{ flex: 1, minWidth: 0 }}>
          <Group justify="space-between" wrap="nowrap" gap={8}>
            <Group gap={8} wrap="nowrap" style={{ minWidth: 0 }}>
              <Text fz={big ? 17 : 15} fw={m.seen ? 550 : 700} truncate c={m.seen ? 'var(--pm-text)' : undefined} style={m.seen ? { opacity: 0.88 } : undefined}>
                {addrLabel(m.from)}
              </Text>
              {(m.thread_count ?? 1) > 1 && (
                <Text span fz={13} fw={600} c="var(--pm-text-2)" className="pm-num" style={{ flexShrink: 0 }}>
                  {m.thread_count}
                </Text>
              )}
              {!big && m.identity && <IdentityPill match={m.identity} identities={identities} />}
            </Group>
            <Group gap={6} wrap="nowrap" style={{ flexShrink: 0 }} className="pm-row-meta">
              {m.has_attachments && <IconPaperclip size={14} color="var(--pm-text-2)" />}
              {m.flagged && <IconStarFilled size={14} color="var(--pm-text)" />}
              <Text fz={big ? 14 : 13} fw={m.seen ? 500 : 600} c="var(--pm-text-2)" className="pm-num">
                {listDate(m.date)}
              </Text>
              {!m.seen && <span className="pm-unread-dot" aria-hidden />}
            </Group>
          </Group>
          <Text fz={big ? 15 : 13} truncate mt={big ? 2 : 3} c="var(--pm-text-2)">
            <span style={{ color: 'var(--pm-text)', fontWeight: m.seen ? 450 : 600, opacity: m.seen ? 0.9 : 1 }}>{m.subject || '(no subject)'}</span>
            {m.preview ? ` · ${m.preview}` : ''}
          </Text>
        </div>
      </div>
    </div>
  );
}

function BadgeMark({ identity, address }: { identity: Identity | undefined; address: string }) {
  return (
    <span className="pm-avatar-badge" title={address} data-img={identity?.avatar ? 'true' : undefined}>
      {identity?.avatar ? <img src={`/api/identities/${identity.id}/avatar?v=${identity.avatar}`} alt="" /> : monogram(identity, address)}
    </span>
  );
}
