import { useState } from 'react';
import { Button, Group, Select, Stack, Text } from '@mantine/core';
import { modals } from '@mantine/modals';
import { notifications } from '@mantine/notifications';
import { useQuery, useQueryClient } from '@tanstack/react-query';
import { IconBell, IconCheck, IconInbox, IconNews, IconReceipt, IconUser, IconWand } from '@tabler/icons-react';
import { api } from '../lib/api';
import { CATEGORIES, categoryLabel, type Category, type Tab } from '../lib/inbox';
import { UNIFIED } from '../hooks/data';

export const TAB_ICONS = { people: IconUser, newsletters: IconNews, receipts: IconReceipt, notifications: IconBell, all: IconInbox };
const TABS: { id: Tab; label: string }[] = [...CATEGORIES, { id: 'all', label: 'All mail' }];

export interface TabCounts {
  unread: Record<Category, number>;
  /** more unread mail than was counted */
  more: boolean;
}

/** Unread mail per tab. The key starts like the lists, so it is refreshed with them. */
export const useTabCounts = (accountId: number, enabled: boolean) =>
  useQuery({
    queryKey: ['messages', accountId, 'tab-counts'],
    queryFn: () => api.get<TabCounts>(`/inbox/tabs${accountId === UNIFIED ? '' : `?account_id=${accountId}`}`),
    enabled,
    staleTime: 60_000,
  });

export function InboxTabs({ tab, counts, onPick }: { tab: Tab; counts?: TabCounts; onPick: (t: Tab) => void }) {
  return (
    <div className="pm-itabs" role="tablist" aria-label="Inbox">
      {TABS.map(({ id, label }) => {
        const Icon = TAB_ICONS[id];
        const n = id === 'all' ? 0 : (counts?.unread[id] ?? 0);
        const count = n > 99 ? '99+' : String(n);
        return (
          <button
            key={id}
            type="button"
            role="tab"
            className="pm-itab"
            aria-selected={tab === id}
            aria-label={n ? `${label}, ${count} unread` : label}
            title={label}
            onClick={() => onPick(id)}
          >
            <Icon size={17} stroke={1.75} aria-hidden />
            <span className="pm-itab-label">
              <span>{label}</span>
            </span>
            {n > 0 && <span className="pm-itab-count pm-num">{count}</span>}
          </button>
        );
      })}
    </div>
  );
}

// ------------------------------------------------------------------ senders

export interface Sender {
  account_id: number;
  address: string;
  name?: string | null;
}

/** Everything that shows mail by tab, after a sender moved or mail was cleaned up. */
export function useRefreshInbox() {
  const qc = useQueryClient();
  return () => {
    for (const key of ['messages', 'folders', 'newsletters', 'senders']) void qc.invalidateQueries({ queryKey: [key] });
  };
}

function MoveSender({ sender, current, onDone }: { sender: Sender; current?: string; onDone: () => void }) {
  const [busy, setBusy] = useState(false);
  const refresh = useRefreshInbox();
  const move = async (category: Category | null) => {
    setBusy(true);
    try {
      await api.put('/inbox/senders', { address: sender.address, category });
      refresh();
      onDone();
      notifications.show({ message: category ? `Mail from ${sender.name || sender.address} is now in ${categoryLabel(category)}` : `Mail from ${sender.name || sender.address} is sorted automatically again` });
    } catch (e) {
      notifications.show({ color: 'red', title: 'Could not move the sender', message: (e as Error).message });
      setBusy(false);
    }
  };
  return (
    <Stack gap={14}>
      <Text fz={14} c="dimmed" style={{ overflowWrap: 'anywhere' }}>
        Where should mail from {sender.address} go? This counts for the mail you have and for new mail.
      </Text>
      <Stack gap={6}>
        {CATEGORIES.map(({ id, label }) => {
          const Icon = TAB_ICONS[id];
          return (
            <Button key={id} variant="default" justify="flex-start" disabled={busy} leftSection={<Icon size={17} stroke={1.75} />} rightSection={current === id ? <IconCheck size={16} aria-label="Now here" /> : undefined} onClick={() => move(id)}>
              {label}
            </Button>
          );
        })}
        <Button variant="subtle" justify="flex-start" disabled={busy} leftSection={<IconWand size={17} stroke={1.75} />} onClick={() => move(null)}>
          Sort automatically
        </Button>
      </Stack>
    </Stack>
  );
}

export const openMoveSender = (sender: Sender, current?: string) => {
  const id = 'move-sender';
  modals.open({ modalId: id, title: 'Move sender', centered: true, size: 'sm', children: <MoveSender sender={sender} current={current} onDone={() => modals.close(id)} /> });
};

const AGES = [
  { value: '0', label: 'All of it' },
  { value: '30', label: 'Older than a month' },
  { value: '90', label: 'Older than 3 months' },
  { value: '365', label: 'Older than a year' },
];
const mails = (n: number) => `${n.toLocaleString()} mail${n === 1 ? '' : 's'}`;

function CleanUp({ senders, onDone }: { senders: Sender[]; onDone: () => void }) {
  const [days, setDays] = useState('30');
  const [busy, setBusy] = useState<'archive' | 'delete' | null>(null);
  const refresh = useRefreshInbox();
  const call = async (action: 'archive' | 'delete', dry: boolean) => {
    let n = 0;
    for (const s of senders) n += (await api.post<{ count: number }>('/newsletters/clean', { account_id: s.account_id, address: s.address, action, older_than_days: Number(days), dry })).count;
    return n;
  };
  const { data: count, error, isFetching } = useQuery({
    queryKey: ['newsletters', 'clean', senders.map((s) => `${s.account_id}|${s.address}`), days],
    queryFn: () => call('archive', true),
    staleTime: 0,
    gcTime: 0,
  });
  const go = async (action: 'archive' | 'delete') => {
    setBusy(action);
    try {
      const n = await call(action, false);
      notifications.show({ message: action === 'archive' ? `${mails(n)} archived` : `${mails(n)} moved to Trash` });
      onDone();
    } catch (e) {
      notifications.show({ color: 'red', title: 'Clean-up stopped', message: (e as Error).message });
      setBusy(null);
    }
    refresh();
  };
  const ready = !isFetching && !error && !!count;
  return (
    <Stack gap={14}>
      <Text fz={14} c="dimmed" style={{ overflowWrap: 'anywhere' }}>
        Clears mail from {senders.length === 1 ? senders[0].address : `${senders.length} senders`} out of your inbox. Starred mail and other folders are left alone.
      </Text>
      <Select label="Which mail" data={AGES} value={days} onChange={(v) => v && setDays(v)} allowDeselect={false} disabled={!!busy} />
      <Text fz={14} role="status" c={error ? 'var(--mantine-color-red-text)' : undefined}>
        {error ? (error as Error).message : isFetching ? 'Counting…' : count ? `${mails(count)} found` : 'Nothing to clean up'}
      </Text>
      <Group justify="flex-end" gap={8}>
        <Button variant="default" disabled={!ready || !!busy} loading={busy === 'archive'} onClick={() => go('archive')}>
          Archive
        </Button>
        <Button color="red" disabled={!ready || !!busy} loading={busy === 'delete'} onClick={() => go('delete')}>
          Move to Trash
        </Button>
      </Group>
    </Stack>
  );
}

export const openCleanUp = (senders: Sender[]) => {
  const id = 'clean-up';
  modals.open({ modalId: id, title: 'Clean up', centered: true, size: 'sm', children: <CleanUp senders={senders} onDone={() => modals.close(id)} /> });
};
