import { useEffect, useMemo, useState } from 'react';
import { Modal, TextInput, Stack, Text, UnstyledButton } from '@mantine/core';
import { useQuery } from '@tanstack/react-query';
import { useNavigate } from 'react-router';
import { useAccounts, useFolders } from '../hooks/data';
import { useCompose } from './Compose';
import { api } from '../lib/api';

type Item = { id: string; label: string; hint?: string; run: () => void };

type SavedSearch = { id: number; name: string; query: string };

export function CommandPalette() {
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
      }
    };
    window.addEventListener('keydown', onKey);
    return () => window.removeEventListener('keydown', onKey);
  }, []);

  const items = useMemo(() => {
    const base: Item[] = [
      { id: 'compose', label: 'Compose', hint: 'c', run: () => compose({ mode: 'new', accountId }) },
      { id: 'settings', label: 'Settings', run: () => navigate('/settings') },
      { id: 'calendar', label: 'Calendar', run: () => navigate('/calendar') },
      { id: 'contacts', label: 'Contacts', run: () => navigate('/contacts') },
      { id: 'tasks', label: 'Tasks', run: () => navigate('/tasks') },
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
    return needle ? base.filter((i) => `${i.label} ${i.hint ?? ''}`.toLowerCase().includes(needle)) : base;
  }, [q, folders, accountId, compose, navigate, saved]);

  const run = (item: Item) => {
    setOpen(false);
    item.run();
  };

  return (
    <Modal opened={open} onClose={() => setOpen(false)} title="Command palette" size="md" centered>
      <TextInput
        placeholder="Type a command"
        value={q}
        onChange={(e) => setQ(e.currentTarget.value)}
        data-autofocus
        onKeyDown={async (e) => {
          if (e.key === 'Enter' && items[0]) run(items[0]);
          if (e.key === 'Enter' && q.startsWith('?')) {
            e.preventDefault();
            const query = q.slice(1).trim();
            if (query) {
              await api.get(`/search?q=${encodeURIComponent(query)}`);
              navigate(accountId ? `/mail/${accountId}/INBOX?q=${encodeURIComponent(query)}` : '/');
              setOpen(false);
            }
          }
        }}
      />
      <Stack gap={4} mt={12} mah={320} style={{ overflow: 'auto' }}>
        {items.map((item) => (
          <UnstyledButton key={item.id} className="pm-cmd-item" onClick={() => run(item)}>
            <Text size="sm">{item.label}</Text>
            {item.hint ? (
              <Text size="xs" c="dimmed">
                {item.hint}
              </Text>
            ) : null}
          </UnstyledButton>
        ))}
        {items.length === 0 && (
          <Text size="sm" c="dimmed">
            No matches
          </Text>
        )}
      </Stack>
      <Text size="xs" c="dimmed" mt={10}>
        Ctrl/Cmd+K · prefix search with ?query
      </Text>
    </Modal>
  );
}
