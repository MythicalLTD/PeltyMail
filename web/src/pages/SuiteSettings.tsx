import { useEffect, useState, type ComponentType, type ReactNode } from 'react';
import { Box, Button, PasswordInput, Select, Stack, Switch, Text, TextInput, Textarea } from '@mantine/core';
import { notifications } from '@mantine/notifications';
import { useQuery, useQueryClient } from '@tanstack/react-query';
import { IconPlus, IconTrash } from '@tabler/icons-react';
import { api } from '../lib/api';
import { useAccounts, useMe } from '../hooks/data';
import { Circle, Group as RowGroup, ListRow } from '../components/ui';
import { SmimeSettings } from '../components/Smime';
import { generateKeyPair, loadLocalKey } from '../lib/pgp';

type PageProps = { title: string; back?: boolean; action?: ReactNode; children: ReactNode };
type PageComp = ComponentType<PageProps>;

export function SuiteEncryptionPage({ Page }: { Page: PageComp }) {
  const { data: me } = useMe();
  const qc = useQueryClient();
  const { data: keys = [], refetch } = useQuery({
    queryKey: ['pgp-keys'],
    queryFn: () => api.get<{ id: number; email: string; fingerprint: string }[]>('/pgp/keys'),
  });
  const local = loadLocalKey();

  return (
    <Page title="Encryption">
      <SmimeSettings />
      <RowGroup title="PGP on this device" footer="Private keys stay in this browser. Public keys are stored on the server for recipients.">
        <ListRow
          title={local ? `Key for ${local.email}` : 'No local key yet'}
          subtitle={local ? local.fingerprint : 'Generate a key to encrypt and decrypt mail'}
          chevron={false}
        />
        <ListRow
          title={local ? 'Regenerate keypair' : 'Generate keypair'}
          chevron={false}
          onClick={async () => {
            try {
              const pair = await generateKeyPair(me?.email || 'me@local', me?.name || 'Me');
              await api.put('/pgp/keys', { email: pair.email, fingerprint: pair.fingerprint, armored: pair.publicArmored });
              refetch();
              notifications.show({ message: 'Keypair ready on this device' });
            } catch (e) {
              notifications.show({ message: (e as Error).message });
            }
          }}
        />
      </RowGroup>
      <RowGroup title="Public PGP keys on server">
        {keys.map((k) => (
          <ListRow
            key={k.id}
            title={k.email}
            subtitle={k.fingerprint}
            chevron={false}
            right={
              <Circle
                size={36}
                label="Remove"
                onClick={async () => {
                  await api.del(`/pgp/keys/${k.id}`);
                  refetch();
                }}
              >
                <IconTrash size={16} />
              </Circle>
            }
          />
        ))}
        {keys.length === 0 && <ListRow title="None published yet" chevron={false} />}
      </RowGroup>
      <Text size="sm" c="dimmed" px={4}>
        Compose can encrypt when a recipient pubkey is known. Encrypted bodies show a Decrypt action in the reader.
      </Text>
      {void qc}
    </Page>
  );
}

export function SuiteAiPage({ Page }: { Page: PageComp }) {
  const { data: me } = useMe();
  const { data: settings, refetch } = useQuery({
    queryKey: ['ai-settings'],
    queryFn: () =>
      api.get<{
        enabled: boolean;
        provider: string;
        model: string;
        base_url?: string | null;
        has_key: boolean;
        user_opt_in: boolean;
        can_admin: boolean;
      }>('/ai/settings'),
  });
  const [admin, setAdmin] = useState({ enabled: false, provider: 'openai', model: 'gpt-4o-mini', base_url: '', api_key: '' });

  useEffect(() => {
    if (!settings) return;
    setAdmin((a) => ({
      ...a,
      enabled: settings.enabled,
      provider: settings.provider,
      model: settings.model,
      base_url: settings.base_url || '',
    }));
  }, [settings]);

  return (
    <Page title="AI assist">
      <RowGroup title="Your preference" footer="Bodies are only sent to the configured provider when you turn this on.">
        <Box className="pm-settings-switch">
          <Switch
            size="md"
            label="Allow AI assist on this account"
            checked={!!settings?.user_opt_in}
            onChange={async (e) => {
              await api.put('/ai/opt-in', { enabled: e.currentTarget.checked });
              refetch();
            }}
          />
        </Box>
      </RowGroup>
      {settings?.can_admin || me?.is_admin ? (
        <RowGroup title="Server provider" footer="API keys stay on the server and are never returned to clients.">
          <Stack p={14} gap={10}>
            <Switch label="Enable AI for this instance" checked={admin.enabled} onChange={(e) => setAdmin({ ...admin, enabled: e.currentTarget.checked })} />
            <TextInput label="Provider" description="openai or anthropic" value={admin.provider} onChange={(e) => setAdmin({ ...admin, provider: e.currentTarget.value })} />
            <TextInput label="Model" value={admin.model} onChange={(e) => setAdmin({ ...admin, model: e.currentTarget.value })} />
            <TextInput label="Base URL" description="Optional custom endpoint" value={admin.base_url} onChange={(e) => setAdmin({ ...admin, base_url: e.currentTarget.value })} />
            <PasswordInput label="API key" description={settings?.has_key ? 'Saved (leave blank to keep)' : 'Required'} value={admin.api_key} onChange={(e) => setAdmin({ ...admin, api_key: e.currentTarget.value })} />
            <Button
              onClick={async () => {
                try {
                  await api.put('/admin/ai', {
                    enabled: admin.enabled,
                    provider: admin.provider,
                    model: admin.model,
                    base_url: admin.base_url || null,
                    api_key: admin.api_key || undefined,
                  });
                  setAdmin((a) => ({ ...a, api_key: '' }));
                  refetch();
                  notifications.show({ message: 'AI settings saved' });
                } catch (e) {
                  notifications.show({ message: (e as Error).message });
                }
              }}
            >
              Save provider
            </Button>
          </Stack>
        </RowGroup>
      ) : (
        <Text size="sm" c="dimmed" px={4}>
          {settings?.enabled ? `Provider: ${settings.provider} · ${settings.model}` : 'AI is off on this server.'}
        </Text>
      )}
    </Page>
  );
}

export function SuiteVacationPage({ Page }: { Page: PageComp }) {
  const { data: accounts = [] } = useAccounts();
  const [accountId, setAccountId] = useState<number | null>(null);
  const id = accountId ?? accounts[0]?.id;
  const { data, refetch, error, isPending } = useQuery({
    queryKey: ['vacation', id],
    enabled: !!id,
    queryFn: () =>
      api.get<{
        enabled: boolean;
        subject: string;
        body: string;
        start_at: number | null;
        end_at: number | null;
        reply_interval_hours: number;
        exchange?: boolean;
        external_body?: string;
        audience?: string;
      }>(`/accounts/${id}/vacation`),
  });
  const [form, setForm] = useState({ enabled: false, subject: '', body: '', reply_interval_hours: 24, external_body: '', audience: 'none', start_at: null as number | null, end_at: null as number | null });
  const exchange = !!data?.exchange;
  useEffect(() => {
    if (data) setForm({ enabled: data.enabled, subject: data.subject, body: data.body, reply_interval_hours: data.reply_interval_hours, external_body: data.external_body === data.body ? '' : (data.external_body ?? ''), audience: data.audience ?? 'none', start_at: data.start_at, end_at: data.end_at });
  }, [data]);
  // datetime-local speaks local time without a zone
  const toField = (ts: number | null) => (ts ? new Date(ts * 1000 - new Date(ts * 1000).getTimezoneOffset() * 60_000).toISOString().slice(0, 16) : '');
  const fromField = (v: string) => (v ? Math.floor(new Date(v).getTime() / 1000) : null);

  return (
    <Page title="Vacation">
      <RowGroup title="Mailbox">
        {accounts.map((a) => (
          <ListRow key={a.id} title={a.name} subtitle={a.email} chevron={false} active={a.id === id} onClick={() => setAccountId(a.id)} />
        ))}
      </RowGroup>
      {id && isPending && <Text size="sm" c="dimmed" px={14}>Loading…</Text>}
      {id && !data && error && <Text size="sm" c="dimmed" px={14}>{(error as Error).message}</Text>}
      {id && data && (
        <RowGroup title="Auto-reply" footer={exchange ? 'Kept on your Exchange server, so it also works while PeltyMail is off and shows up in Outlook. Each sender gets one reply.' : 'Sends at most once per sender within the interval while enabled.'}>
          <Stack p={14} gap={10}>
            <Switch label="Turn on vacation reply" checked={form.enabled} onChange={(e) => setForm({ ...form, enabled: e.currentTarget.checked })} />
            {exchange && (
              <>
                <TextInput type="datetime-local" label="From (optional)" value={toField(form.start_at)} onChange={(e) => setForm({ ...form, start_at: fromField(e.currentTarget.value) })} />
                <TextInput type="datetime-local" label="Until (optional)" value={toField(form.end_at)} onChange={(e) => setForm({ ...form, end_at: fromField(e.currentTarget.value) })} />
              </>
            )}
            {!exchange && <TextInput label="Subject" value={form.subject} onChange={(e) => setForm({ ...form, subject: e.currentTarget.value })} />}
            <Textarea label={exchange ? 'Message to colleagues' : 'Message'} minRows={4} value={form.body} onChange={(e) => setForm({ ...form, body: e.currentTarget.value })} />
            {exchange ? (
              <>
                <Select
                  label="People outside your organisation"
                  allowDeselect={false}
                  data={[
                    { value: 'all', label: 'Everyone gets a reply' },
                    { value: 'known', label: 'Only my contacts get a reply' },
                    { value: 'none', label: 'Nobody gets a reply' },
                  ]}
                  value={form.audience}
                  onChange={(v) => setForm({ ...form, audience: v ?? 'none' })}
                />
                {form.audience !== 'none' && (
                  <Textarea label="Message to people outside" placeholder="Same as for colleagues" minRows={4} autosize value={form.external_body} onChange={(e) => setForm({ ...form, external_body: e.currentTarget.value })} />
                )}
              </>
            ) : (
              <TextInput
                label="Reply interval (hours)"
                type="number"
                value={String(form.reply_interval_hours)}
                onChange={(e) => setForm({ ...form, reply_interval_hours: Number(e.currentTarget.value) || 24 })}
              />
            )}
            <Button
              onClick={async () => {
                try {
                  await api.put(`/accounts/${id}/vacation`, form);
                  refetch();
                  notifications.show({ message: 'Vacation settings saved' });
                } catch (e) {
                  notifications.show({ message: (e as Error).message });
                }
              }}
            >
              Save
            </Button>
          </Stack>
        </RowGroup>
      )}
    </Page>
  );
}

export function SuiteLabelsPage({ Page }: { Page: PageComp }) {
  const qc = useQueryClient();
  const [name, setName] = useState('');
  const [searchName, setSearchName] = useState('');
  const [searchQuery, setSearchQuery] = useState('');
  const { data: labels = [], refetch } = useQuery({
    queryKey: ['labels'],
    queryFn: () => api.get<{ id: number; name: string; color: string; keyword: string }[]>('/labels'),
  });
  const { data: saved = [], refetch: refetchSaved } = useQuery({
    queryKey: ['saved-searches'],
    queryFn: () => api.get<{ id: number; name: string; query: string }[]>('/saved-searches'),
  });

  return (
    <Page title="Labels & search">
      <RowGroup title="Labels" footer="Applied as IMAP keywords when the provider allows it.">
        {labels.map((l) => (
          <ListRow
            key={l.id}
            title={l.name}
            subtitle={l.keyword}
            chevron={false}
            right={
              <Circle
                size={36}
                label="Delete"
                onClick={async () => {
                  await api.del(`/labels/${l.id}`);
                  refetch();
                }}
              >
                <IconTrash size={16} />
              </Circle>
            }
          />
        ))}
        <Stack p={12} gap={8}>
          <TextInput placeholder="New label name" value={name} onChange={(e) => setName(e.currentTarget.value)} />
          <Button
            leftSection={<IconPlus size={16} />}
            disabled={!name.trim()}
            onClick={async () => {
              await api.post('/labels', { name: name.trim() });
              setName('');
              refetch();
            }}
          >
            Add label
          </Button>
        </Stack>
      </RowGroup>
      <RowGroup title="Saved searches" footer="Operators: from: to: has:attachment is:unread before:YYYY-MM-DD after:YYYY-MM-DD">
        {saved.map((s) => (
          <ListRow
            key={s.id}
            title={s.name}
            subtitle={s.query}
            chevron={false}
            right={
              <Circle
                size={36}
                label="Delete"
                onClick={async () => {
                  await api.del(`/saved-searches/${s.id}`);
                  refetchSaved();
                }}
              >
                <IconTrash size={16} />
              </Circle>
            }
          />
        ))}
        <Stack p={12} gap={8}>
          <TextInput placeholder="Name" value={searchName} onChange={(e) => setSearchName(e.currentTarget.value)} />
          <TextInput placeholder="Query" value={searchQuery} onChange={(e) => setSearchQuery(e.currentTarget.value)} />
          <Button
            disabled={!searchName.trim() || !searchQuery.trim()}
            onClick={async () => {
              await api.post('/saved-searches', { name: searchName.trim(), query: searchQuery.trim() });
              setSearchName('');
              setSearchQuery('');
              refetchSaved();
              qc.invalidateQueries({ queryKey: ['saved-searches'] });
            }}
          >
            Save search
          </Button>
        </Stack>
      </RowGroup>
    </Page>
  );
}
