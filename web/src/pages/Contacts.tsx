import { useState } from 'react';
import { Button, PasswordInput, Select, Stack, TextInput, Textarea } from '@mantine/core';
import { notifications } from '@mantine/notifications';
import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query';
import { IconPlus, IconRefresh, IconUser } from '@tabler/icons-react';
import { api } from '../lib/api';
import { useAccounts } from '../hooks/data';
import { AppFrame } from '../components/Shell';
import { Circle, Group as RowGroup, ListRow, Sheet } from '../components/ui';

type Contact = {
  id: number;
  email: string;
  name?: string | null;
  phone?: string | null;
  org?: string | null;
  notes?: string | null;
  source: string;
  times: number;
};

type Source = { id: number; kind: string; url?: string | null; account_id?: number | null };

export function ContactsPage() {
  const qc = useQueryClient();
  const [q, setQ] = useState('');
  const [edit, setEdit] = useState<Partial<Contact> & { open: boolean }>({ open: false });
  const [sourceOpen, setSourceOpen] = useState(false);
  const [sourceForm, setSourceForm] = useState({
    kind: 'carddav',
    url: '',
    auth_user: '',
    auth_pass: '',
    account_id: '' as string,
  });
  const { data: accounts = [] } = useAccounts();
  const oauthAccounts = accounts.filter((a) => a.auth_type === 'google' || a.auth_type === 'microsoft');
  const passwordAccounts = accounts.filter((a) => a.auth_type === 'password' && !a.shared);
  const [adding, setAdding] = useState(false);

  const { data: contacts = [] } = useQuery({
    queryKey: ['contacts', q],
    queryFn: () => api.get<Contact[]>(`/contacts${q ? `?q=${encodeURIComponent(q)}` : ''}`),
  });
  const { data: sources = [] } = useQuery({
    queryKey: ['contact-sources'],
    queryFn: () => api.get<Source[]>('/contact-sources'),
  });

  const save = useMutation({
    mutationFn: async () => {
      const body = {
        email: edit.email?.trim() || '',
        name: edit.name || null,
        phone: edit.phone || null,
        org: edit.org || null,
        notes: edit.notes || null,
      };
      if (!body.email.includes('@')) throw new Error('Valid email required');
      if (edit.id) await api.put(`/contacts/${edit.id}`, body);
      else await api.post('/contacts', body);
    },
    onSuccess: () => {
      qc.invalidateQueries({ queryKey: ['contacts'] });
      setEdit({ open: false });
      notifications.show({ message: 'Contact saved' });
    },
    onError: (e: Error) => notifications.show({ message: e.message }),
  });

  return (
    <AppFrame>
      <div className="pm-settings-page pm-prefs-page">
        <header className="pm-prefs-head">
          <h1 className="pm-prefs-title">Contacts</h1>
          <Circle label="Add contact" primary onClick={() => setEdit({ open: true, email: '', name: '', source: 'local' })}>
            <IconPlus size={18} />
          </Circle>
        </header>

        <TextInput placeholder="Search contacts" mb={16} value={q} onChange={(e) => setQ(e.currentTarget.value)} />

        <RowGroup title="People" footer={`${contacts.length} contacts`}>
          {contacts.map((c) => (
            <ListRow
              key={c.id}
              tint="#ac8e68"
              icon={<IconUser size={17} stroke={1.75} color="#fff" />}
              title={c.name || c.email}
              subtitle={[c.email, c.org, c.phone, c.source !== 'local' ? c.source : null].filter(Boolean).join(' · ')}
              onClick={() => setEdit({ open: true, ...c })}
            />
          ))}
          {contacts.length === 0 && <ListRow title="No contacts yet" chevron={false} />}
        </RowGroup>

        <RowGroup title="Sync sources" footer="CardDAV, Exchange Server, or People APIs via a linked OAuth mailbox.">
          {sources.map((s) => (
            <ListRow
              key={s.id}
              title={s.kind === 'exchange' ? 'Exchange' : s.kind}
              subtitle={
                (s.account_id ? accounts.find((a) => a.id === s.account_id)?.email : null) ||
                s.url ||
                (s.account_id ? `Account #${s.account_id}` : '')
              }
              chevron={false}
              right={
                <Circle
                  size={36}
                  label="Sync"
                  onClick={async () => {
                    try {
                      const r = await api.post<{ synced: number; message: string }>(`/contact-sources/${s.id}/sync`);
                      qc.invalidateQueries({ queryKey: ['contacts'] });
                      notifications.show({ message: r.message || `Synced ${r.synced}` });
                    } catch (e) {
                      notifications.show({ message: (e as Error).message });
                    }
                  }}
                >
                  <IconRefresh size={16} />
                </Circle>
              }
            />
          ))}
          <ListRow title="Add sync source" icon={<IconPlus size={18} />} onClick={() => setSourceOpen(true)} />
        </RowGroup>
      </div>

      <Sheet opened={edit.open} onClose={() => setEdit({ open: false })} title={edit.id ? 'Edit contact' : 'New contact'}>
        <Stack>
          <TextInput label="Email" value={edit.email ?? ''} onChange={(e) => setEdit((x) => ({ ...x, email: e.currentTarget.value }))} />
          <TextInput label="Name" value={edit.name ?? ''} onChange={(e) => setEdit((x) => ({ ...x, name: e.currentTarget.value }))} />
          <TextInput label="Phone" value={edit.phone ?? ''} onChange={(e) => setEdit((x) => ({ ...x, phone: e.currentTarget.value }))} />
          <TextInput label="Organization" value={edit.org ?? ''} onChange={(e) => setEdit((x) => ({ ...x, org: e.currentTarget.value }))} />
          <Textarea label="Notes" minRows={2} value={edit.notes ?? ''} onChange={(e) => setEdit((x) => ({ ...x, notes: e.currentTarget.value }))} />
          <Button size="lg" fullWidth loading={save.isPending} onClick={() => save.mutate()}>
            Save
          </Button>
          {edit.id ? (
            <Button
              size="lg"
              fullWidth
              variant="default"
              color="red"
              onClick={async () => {
                await api.del(`/contacts/${edit.id}`);
                qc.invalidateQueries({ queryKey: ['contacts'] });
                setEdit({ open: false });
              }}
            >
              Delete
            </Button>
          ) : null}
        </Stack>
      </Sheet>

      <Sheet opened={sourceOpen} onClose={() => setSourceOpen(false)} title="Add sync source">
        <Stack>
          <Select
            label="Kind"
            data={[
              { value: 'carddav', label: 'CardDAV' },
              { value: 'google', label: 'Google Contacts' },
              { value: 'microsoft', label: 'Microsoft Contacts' },
              { value: 'exchange', label: 'Exchange Server (EWS)' },
            ]}
            value={sourceForm.kind}
            allowDeselect={false}
            onChange={(v) =>
              setSourceForm((s) => ({
                ...s,
                kind: v || 'carddav',
                account_id: v === 'exchange' ? (passwordAccounts[0] ? String(passwordAccounts[0].id) : 'manual') : '',
              }))
            }
          />
          {sourceForm.kind === 'exchange' && (
            <>
              <Select
                label="Exchange mailbox"
                description="Uses the mailbox's Exchange login. Microsoft 365 / Outlook.com: pick Microsoft Contacts instead."
                data={[
                  ...passwordAccounts.map((a) => ({ value: String(a.id), label: a.email })),
                  { value: 'manual', label: 'Enter a login instead' },
                ]}
                value={sourceForm.account_id}
                onChange={(v) => setSourceForm((s) => ({ ...s, account_id: v || 'manual' }))}
                allowDeselect={false}
              />
              {sourceForm.account_id === 'manual' && (
                <>
                  <TextInput
                    label="Username"
                    placeholder="you@company.com or DOMAIN\user"
                    autoCapitalize="none"
                    value={sourceForm.auth_user}
                    onChange={(e) => setSourceForm((s) => ({ ...s, auth_user: e.currentTarget.value }))}
                  />
                  <PasswordInput label="Password" value={sourceForm.auth_pass} onChange={(e) => setSourceForm((s) => ({ ...s, auth_pass: e.currentTarget.value }))} />
                </>
              )}
              <TextInput
                label="EWS URL (optional)"
                placeholder="Found automatically"
                description="e.g. https://mail.company.com/EWS/Exchange.asmx"
                autoCapitalize="none"
                value={sourceForm.url}
                onChange={(e) => setSourceForm((s) => ({ ...s, url: e.currentTarget.value }))}
              />
            </>
          )}
          {sourceForm.kind === 'carddav' && (
            <>
              <TextInput
                label="CardDAV URL"
                description="Address book collection URL"
                value={sourceForm.url}
                onChange={(e) => setSourceForm((s) => ({ ...s, url: e.currentTarget.value }))}
              />
              <TextInput label="Username" value={sourceForm.auth_user} onChange={(e) => setSourceForm((s) => ({ ...s, auth_user: e.currentTarget.value }))} />
              <PasswordInput label="Password" value={sourceForm.auth_pass} onChange={(e) => setSourceForm((s) => ({ ...s, auth_pass: e.currentTarget.value }))} />
            </>
          )}
          {(sourceForm.kind === 'google' || sourceForm.kind === 'microsoft') && (
            <Select
              label="OAuth mailbox"
              description="Reconnect under Settings → Accounts if edit fails (needs contacts write consent)"
              placeholder={oauthAccounts.some((a) => a.auth_type === sourceForm.kind) ? 'Choose mailbox' : `Link a ${sourceForm.kind} mailbox first`}
              data={oauthAccounts
                .filter((a) => a.auth_type === sourceForm.kind)
                .map((a) => ({ value: String(a.id), label: a.email }))}
              value={sourceForm.account_id || null}
              onChange={(v) => setSourceForm((s) => ({ ...s, account_id: v || '' }))}
              allowDeselect={false}
            />
          )}
          <Button
            size="lg"
            fullWidth
            loading={adding}
            onClick={async () => {
              setAdding(true);
              try {
                if ((sourceForm.kind === 'google' || sourceForm.kind === 'microsoft') && !sourceForm.account_id) {
                  throw new Error('Choose an OAuth mailbox');
                }
                const exchange = sourceForm.kind === 'exchange';
                const ownLogin = sourceForm.kind === 'carddav' || (exchange && sourceForm.account_id === 'manual');
                if (exchange && ownLogin && (!sourceForm.auth_user.trim() || !sourceForm.auth_pass)) {
                  throw new Error('Choose an Exchange mailbox or enter a username and password');
                }
                const created = await api.post<Source>('/contact-sources', {
                  kind: sourceForm.kind,
                  url: sourceForm.kind === 'carddav' || exchange ? sourceForm.url || null : null,
                  auth_user: ownLogin ? sourceForm.auth_user || null : null,
                  auth_pass: ownLogin ? sourceForm.auth_pass || null : null,
                  account_id:
                    sourceForm.kind === 'google' || sourceForm.kind === 'microsoft' || (exchange && !ownLogin)
                      ? Number(sourceForm.account_id)
                      : null,
                });
                if (exchange) {
                  const r = await api.post<{ message: string }>(`/contact-sources/${created.id}/sync`).catch(() => null);
                  if (r) notifications.show({ message: r.message });
                  qc.invalidateQueries({ queryKey: ['contacts'] });
                }
                qc.invalidateQueries({ queryKey: ['contact-sources'] });
                setSourceOpen(false);
                setSourceForm({ kind: 'carddav', url: '', auth_user: '', auth_pass: '', account_id: '' });
                notifications.show({ message: 'Sync source added' });
              } catch (e) {
                notifications.show({ message: (e as Error).message });
              } finally {
                setAdding(false);
              }
            }}
          >
            Add
          </Button>
        </Stack>
      </Sheet>
    </AppFrame>
  );
}
