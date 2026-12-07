import { useState } from 'react';
import { Button, Group, Select, Stack, Text, TextInput } from '@mantine/core';
import { useDebouncedValue } from '@mantine/hooks';
import { useInfiniteQuery } from '@tanstack/react-query';
import { api } from '../lib/api';
import { PersonAvatar } from './ui';

interface AuditEntry {
  id: number;
  actor_id: number;
  actor_email: string;
  method: string;
  path: string;
  status: number | null;
  created_at: string;
}
interface AuditPage { entries: AuditEntry[]; total: number; next: number | null }

export function AuditLogs() {
  const [search, setSearch] = useState('');
  const [q] = useDebouncedValue(search, 300);
  const [outcome, setOutcome] = useState('all');
  const logs = useInfiniteQuery({
    queryKey: ['admin-audit', q, outcome],
    initialPageParam: null as number | null,
    queryFn: ({ pageParam }) => {
      const params = new URLSearchParams({ q, outcome });
      if (pageParam != null) params.set('before', String(pageParam));
      return api.get<AuditPage>(`/admin/audit?${params}`);
    },
    getNextPageParam: (last) => last.next ?? undefined,
  });
  const entries = logs.data?.pages.flatMap((page) => page.entries) ?? [];
  return (
    <Stack gap={14} px={20} pb={32}>
      <Group align="end">
        <TextInput label="Search" placeholder="Admin email, resource or method" value={search} onChange={(e) => setSearch(e.currentTarget.value)} style={{ flex: '1 1 240px' }} />
        <Select label="Outcome" value={outcome} onChange={(v) => setOutcome(v || 'all')} allowDeselect={false} data={[{ value: 'all', label: 'All outcomes' }, { value: 'success', label: 'Successful' }, { value: 'failed', label: 'Failed' }, { value: 'pending', label: 'Unconfirmed' }]} />
        <Button size="sm" variant="default" loading={logs.isRefetching} onClick={() => logs.refetch()}>Refresh</Button>
      </Group>
      <Text size="xs" c="dimmed">Records start when this version is installed. Unconfirmed means the final outcome was not recorded. Request bodies and secrets are excluded.</Text>
      {logs.isPending && <Text size="sm" c="dimmed">Loading audit logs…</Text>}
      {logs.isError && <Text size="sm" c="red" role="alert">Could not load audit logs: {logs.error.message}</Text>}
      {logs.data && <Text size="xs" c="dimmed">{entries.length} of {logs.data.pages[0].total} matching events</Text>}
      {!logs.isPending && !logs.isError && !entries.length && <Text size="sm" c="dimmed" py={24}>No events match. Administrative changes will appear here.</Text>}
      <div className="pm-audit-events">
        {entries.map((entry) => (
          <article key={entry.id} className="pm-audit-event">
            <div className="pm-audit-event-heading">
              <Group gap={10}><PersonAvatar person={{ name: entry.actor_email, email: entry.actor_email }} size={32} /><Text size="sm" fw={600} style={{ overflowWrap: 'anywhere' }}>{entry.actor_email}</Text></Group>
              <span className="pm-admin-chip" data-outcome={entry.status == null ? 'pending' : entry.status < 300 ? 'success' : 'failed'}>{entry.status == null ? 'Unconfirmed' : entry.status < 300 ? 'Success' : 'Failed'}{entry.status != null ? ` · ${entry.status}` : ''}</span>
            </div>
            <Text size="sm" style={{ overflowWrap: 'anywhere' }}>{entry.method} {entry.path}</Text>
            <Text size="xs" c="dimmed"><time dateTime={entry.created_at}>{new Date(entry.created_at).toLocaleString()}</time> · Actor #{entry.actor_id} · Event #{entry.id}</Text>
          </article>
        ))}
      </div>
      {logs.hasNextPage && <Button variant="default" loading={logs.isFetchingNextPage} onClick={() => logs.fetchNextPage()}>Load older events</Button>}
    </Stack>
  );
}
