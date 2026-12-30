import { getNotes } from '../lib/notes';
import { useEffect, useMemo, useState } from 'react';
import { Modal, TextInput, Stack, Text, UnstyledButton } from '@mantine/core';
import { useQuery } from '@tanstack/react-query';
import { useNavigate } from 'react-router';
import { useAccounts, useFolders } from '../hooks/data';
import { useCompose } from './Compose';
import { api, type Summary } from '../lib/api';
import { encodeFolder, listDate } from '../lib/format';

type Item = { id: string; label: string; hint?: string; run: () => void };

type SavedSearch = { id: number; name: string; query: string };

type Hit = { account_id: number; folder: string; uid: number; summary: Summary };

/** Opens the search over every folder of every account. */
export const searchAllMail = (query: string) => window.dispatchEvent(new CustomEvent('pm-search-all', { detail: query }));

function MailResults({ query, accounts, onOpen }: { query: string; accounts: { id: number; name: string }[]; onOpen: (h: Hit) => void }) {
  const { data = [], isPending, isError, error } = useQuery({
    queryKey: ['search-all', query],
    queryFn: () => api.get<Hit[]>(`/search?q=${encodeURIComponent(query)}`),
    staleTime: 30_000,
  });
  if (isPending) return <Text size="sm" c="dimmed">Searching every folder…</Text>;
  if (isError) return <Text size="sm" c="dimmed">{(error as Error).message}</Text>;
  if (!data.length) return <Text size="sm" c="dimmed">No messages match “{query}”</Text>;
  return data.map((h) => (
    <UnstyledButton key={`${h.account_id}-${h.folder}-${h.uid}`} className="pm-cmd-item" onClick={() => onOpen(h)}>
      <div style={{ minWidth: 0, flex: 1 }}>
        <Text size="sm" fw={h.summary.seen ? 400 : 600} truncate>
          {h.summary.subject || '(no subject)'}
        </Text>
        <Text size="xs" c="dimmed" truncate>
          {h.summary.from?.name || h.summary.from?.address || 'Unknown sender'} · {accounts.find((a) => a.id === h.account_id)?.name ?? 'Shared'}
        </Text>
      </div>
      <Text size="xs" c="dimmed" style={{ flexShrink: 0 }}>
        {listDate(h.summary.date)}
      </Text>
    </UnstyledButton>
  ));
}

export function CommandPalette() {
  const [search, setSearch] = useState('');
  const [open, setOpen] = useState(false);
  const [q, setQ] = useState('');
  const navigate = useNavigate();
  const compose = useCompose();
  const { data: accounts = [] } = useAccounts();
  const accountId = accounts[0]?.id;
  const { data: folders = [] } = useFolders(accountId);
  const { data: saved = [] } = useQuery({
    queryKey: ['saved-searches'],
    queryFn: () => api.get<SavedSearch[]>('/saved-searches'),
    enabled: open,
    staleTime: 60_000,
  });

  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if ((e.metaKey || e.ctrlKey) && e.key.toLowerCase() === 'k') {
        e.preventDefault();
        setOpen((v) => !v);
        setQ('');
        setSearch('');
      }
    };
    const onSearch = (e: Event) => {
      const query = (e as CustomEvent<string>).detail;
      setQ(query);
      setSearch(query);
      setOpen(true);
    };
    window.addEventListener('keydown', onKey);
    window.addEventListener('pm-search-all', onSearch);
    return () => {
      window.removeEventListener('keydown', onKey);
      window.removeEventListener('pm-search-all', onSearch);
    };
  }, []);

  const items = useMemo(() => {
    const base: Item[] = [
      { id: 'compose', label: 'Compose', hint: 'c', run: () => compose({ mode: 'new', accountId }) },
      { id: 'settings', label: 'Settings', run: () => navigate('/settings') },
      { id: 'calendar', label: 'Calendar', run: () => navigate('/calendar') },
      { id: 'contacts', label: 'Contacts', run: () => navigate('/contacts') },
      { id: 'tasks', label: 'Tasks', run: () => navigate('/tasks') },
      { id: 'assistant', label: 'Assistant', run: () => navigate('/assistant') },
      { id: 'notes', label: 'Notes', run: () => navigate('/notes') },
      { id: 'new-note', label: 'New note', run: () => navigate('/notes?new=1') },
      { id: 'today-note', label: 'Today’s note', run: () => navigate('/notes?today=1') },
      { id: 'newsletters', label: 'Newsletters', hint: 'unsubscribe, clean up', run: () => navigate('/newsletters') },
      { id: 'memos', label: 'Memos', run: () => navigate('/memos') },
      { id: 'security', label: 'Security', run: () => navigate('/settings/security') },
      { id: 'search-help', label: 'Search mail…', hint: 'from: to: has:attachment', run: () => navigate(accountId ? `/mail/${accountId}/INBOX?q=` : '/settings') },
    ];
    for (const s of saved) {
      base.push({
        id: `saved-${s.id}`,
        label: s.name,
        hint: s.query,
        run: () =>
          navigate(
            accountId
              ? `/mail/${accountId}/INBOX?q=${encodeURIComponent(s.query)}`
              : `/settings`,
          ),
      });
    }
    for (const f of folders.filter((x) => x.selectable).slice(0, 20)) {
      base.push({
        id: `f-${f.path}`,
        label: `Go to ${f.name || f.path}`,
        run: () => navigate(`/mail/${accountId}/${encodeURIComponent(f.path)}`),
      });
    }
    const needle = q.trim().toLowerCase();
    if (needle) {
      for (const n of getNotes().notes.values()) {
        if (!n.trashed) base.push({ id: `note-${n.key}`, label: n.title, hint: 'Note', run: () => navigate(`/notes/${n.key}`) });
      }
    }
    return needle ? base.filter((i) => `${i.label} ${i.hint ?? ''}`.toLowerCase().includes(needle)) : base;
  }, [q, folders, accountId, compose, navigate, saved]);

  const query = q.replace(/^\?/, '').trim();

  const run = (item: Item) => {
    setOpen(false);
    item.run();
  };

  return (
    <Modal opened={open} onClose={() => setOpen(false)} title={search ? 'All mail' : 'Command palette'} size="md" centered>
      <TextInput
        placeholder="Search mail or type a command"
        value={q}
        onChange={(e) => {
          setQ(e.currentTarget.value);
          setSearch('');
        }}
        data-autofocus
        onKeyDown={(e) => {
          if (e.key !== 'Enter' || search) return;
          if (items[0] && !q.startsWith('?')) run(items[0]);
          else if (query) setSearch(query);
        }}
      />
      <Stack gap={4} mt={12} mah={320} style={{ overflow: 'auto' }}>
        {search && (
          <MailResults
            query={search}
            accounts={accounts}
            onOpen={(h) => {
              setOpen(false);
              navigate(`/mail/${h.account_id}/${encodeFolder(h.folder)}/${h.uid}`);
            }}
          />
        )}
        {!search && query && (
          <UnstyledButton className="pm-cmd-item" onClick={() => setSearch(query)}>
            <Text size="sm">Search all mail for “{query}”</Text>
          </UnstyledButton>
        )}
        {(search ? [] : items).map((item) => (
          <UnstyledButton key={item.id} className="pm-cmd-item" onClick={() => run(item)}>
            <Text size="sm">{item.label}</Text>
            {item.hint ? (
              <Text size="xs" c="dimmed">
                {item.hint}
              </Text>
            ) : null}
          </UnstyledButton>
        ))}
      </Stack>
      <Text size="xs" c="dimmed" mt={10}>
        Ctrl/Cmd+K · from: to: has:attachment is:unread before:2026-01-31
      </Text>
    </Modal>
  );
}
