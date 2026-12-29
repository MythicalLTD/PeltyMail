import { appServer } from '../lib/desktop';
import { useEffect, useState, type ComponentType, type ReactNode } from 'react';
import { ActionIcon, Button, Code, CopyButton, FileButton, Group, MultiSelect, SegmentedControl, Select, Stack, Switch, Text, TextInput, Textarea } from '@mantine/core';
import { modals } from '@mantine/modals';
import { notifications } from '@mantine/notifications';
import { useQuery, useQueryClient } from '@tanstack/react-query';
import {
  IconArrowDown,
  IconArrowUp,
  IconBrandDiscord,
  IconCheck,
  IconCopy,
  IconFilter,
  IconPlayerPlay,
  IconPlus,
  IconTemplate,
  IconTrash,
  IconUser,
  IconWebhook,
} from '@tabler/icons-react';
import { api, type ContactInfo, type Rule, type RuleActions, type RuleConditions, type Template, type Webhook } from '../lib/api';
import { stripHtml, useRules, useTemplates, useWebhooks } from '../hooks/automation';
import { useAccounts, useContacts, useFolders } from '../hooks/data';
import { Avatar, EmptyState, Group as RowGroup, ListRow, Sheet } from '../components/ui';
import { useAppName } from '../lib/brand';

type PageComp = ComponentType<{ title: string; back?: boolean; action?: ReactNode; children: ReactNode }>;

const err = (e: unknown) => notifications.show({ message: (e as Error).message });

export { useRules, useTemplates, useWebhooks, stripHtml } from '../hooks/automation';

function AddButton({ onClick, label }: { onClick: () => void; label: string }) {
  return (
    <Button leftSection={<IconPlus size={16} />} onClick={onClick} radius="xl">
      {label}
    </Button>
  );
}

// ================================================================== rules

export function describeRule(r: Rule, labels: { id: number; name: string }[] = []): string {
  const c = r.conditions;
  const parts: string[] = [];
  if (c.from) parts.push(`from “${c.from}”`);
  if (c.to) parts.push(`to ${c.to}`);
  if (c.subject) parts.push(`subject has “${c.subject}”`);
  if (c.has_attachment) parts.push('has attachments');
  if (c.body) parts.push(`body has “${c.body}”`);
  if (c.list_id) parts.push(`List-Id has “${c.list_id}”`);
  if (c.header_name) {
    parts.push(
      c.header_contains
        ? `header ${c.header_name} has “${c.header_contains}”`
        : `has header ${c.header_name}`,
    );
  }
  if (c.size_gt) parts.push(`larger than ${Math.round(c.size_gt / 1024)} KB`);
  if (c.to_me_only) parts.push('to me only');
  if (c.regex) {
    const field = c.regex_field && c.regex_field !== 'any' ? ` in ${c.regex_field}` : '';
    parts.push(`regex /${c.regex}/${field}`);
  }
  const a = r.actions;
  const acts: string[] = [];
  if (a.move_to) acts.push(`move to ${a.move_to}`);
  if (a.mark_read) acts.push('mark read');
  if (a.star) acts.push('star');
  if (a.notify === 'never') acts.push('no notification');
  if (a.notify === 'always') acts.push('always notify');
  if (a.webhook_id) acts.push('webhook');
  if (a.label_ids?.length) {
    const names = a.label_ids.map((id) => labels.find((l) => l.id === id)?.name ?? `#${id}`);
    acts.push(`label ${names.join(', ')}`);
  }
  return `${parts.join(c.match_all ? ' and ' : ' or ')} → ${acts.join(', ') || 'no actions'}`;
}

export function RulesPage({ Page }: { Page: PageComp }) {
  const { data: rules = [] } = useRules();
  const { data: labels = [] } = useQuery({
    queryKey: ['labels'],
    queryFn: () => api.get<{ id: number; name: string; color: string; keyword: string }[]>('/labels'),
  });
  const qc = useQueryClient();
  const [editing, setEditing] = useState<Rule | 'new' | null>(null);

  const move = async (i: number, d: -1 | 1) => {
    const ids = rules.map((r) => r.id);
    const j = i + d;
    if (j < 0 || j >= ids.length) return;
    [ids[i], ids[j]] = [ids[j], ids[i]];
    await api.put('/rules/order', { ids });
    qc.invalidateQueries({ queryKey: ['rules'] });
  };

  return (
    <Page title="Rules" back action={<AddButton label="New rule" onClick={() => setEditing('new')} />}>
      {rules.length === 0 ? (
        <EmptyState
          icon={<IconFilter size={28} stroke={1.5} />}
          title="No rules yet"
          text="Sort new mail automatically: move receipts to a folder, star mail from your boss, mute a noisy address."
        />
      ) : (
        <RowGroup footer="Rules run top to bottom on new mail. The first rule that moves a message decides its folder.">
          {rules.map((r, i) => (
            <ListRow
              key={r.id}
              icon={<IconFilter size={18} stroke={1.75} />}
              title={
                <>
                  {r.name}
                  {!r.enabled && <Text span c="dimmed" fz={13}> · off</Text>}
                </>
              }
              subtitle={describeRule(r, labels)}
              onClick={() => setEditing(r)}
              chevron={false}
              right={
                <Group gap={2} wrap="nowrap" onClick={(e) => e.stopPropagation()}>
                  <ActionIcon variant="subtle" color="gray" disabled={i === 0} onClick={() => move(i, -1)} aria-label="Move up">
                    <IconArrowUp size={16} />
                  </ActionIcon>
                  <ActionIcon variant="subtle" color="gray" disabled={i === rules.length - 1} onClick={() => move(i, 1)} aria-label="Move down">
                    <IconArrowDown size={16} />
                  </ActionIcon>
                </Group>
              }
            />
          ))}
        </RowGroup>
      )}
      <Sheet opened={editing !== null} onClose={() => setEditing(null)} title={editing === 'new' ? 'New rule' : 'Edit rule'}>
        {editing !== null && (
          <RuleForm rule={editing === 'new' ? undefined : editing} labels={labels} onDone={() => setEditing(null)} />
        )}
      </Sheet>
    </Page>
  );
}

function RuleForm({
  rule,
  labels,
  onDone,
}: {
  rule?: Rule;
  labels: { id: number; name: string }[];
  onDone: () => void;
}) {
  const qc = useQueryClient();
  const { data: accounts = [] } = useAccounts();
  const { data: hooks = [] } = useWebhooks();
  const [name, setName] = useState(rule?.name ?? '');
  const [enabled, setEnabled] = useState(rule?.enabled ?? true);
  const [accountId, setAccountId] = useState<string>(rule?.account_id ? String(rule.account_id) : 'all');
  const [c, setC] = useState<RuleConditions>(rule?.conditions ?? { match_all: true });
  const [a, setA] = useState<RuleActions>(rule?.actions ?? { mark_read: false, star: false, label_ids: [] });
  const [busy, setBusy] = useState(false);
  const folderAccount = accountId === 'all' ? accounts[0]?.id : Number(accountId);
  const { data: folders = [] } = useFolders(folderAccount);

  const save = async () => {
    setBusy(true);
    try {
      const body = { name, enabled, account_id: accountId === 'all' ? null : Number(accountId), conditions: c, actions: a };
      if (rule) await api.put(`/rules/${rule.id}`, body);
      else await api.post('/rules', body);
      await qc.invalidateQueries({ queryKey: ['rules'] });
      onDone();
    } catch (e) {
      err(e);
    } finally {
      setBusy(false);
    }
  };

  const runNow = async () => {
    if (!rule) return;
    setBusy(true);
    try {
      const r = await api.post<{ matched: number }>(`/rules/${rule.id}/run`);
      notifications.show({ message: r.matched ? `Applied to ${r.matched} message${r.matched === 1 ? '' : 's'}` : 'No messages in the inbox match' });
      qc.invalidateQueries({ queryKey: ['messages'] });
    } catch (e) {
      err(e);
    } finally {
      setBusy(false);
    }
  };

  const remove = () =>
    modals.openConfirmModal({
      title: 'Delete this rule?',
      labels: { confirm: 'Delete', cancel: 'Cancel' },
      confirmProps: { color: 'red' },
      onConfirm: async () => {
        await api.del(`/rules/${rule!.id}`);
        qc.invalidateQueries({ queryKey: ['rules'] });
        onDone();
      },
    });

  const folderOptions = Array.from(new Set(['', ...folders.map((f) => f.path), ...(a.move_to ? [a.move_to] : [])])).map((p) => ({ value: p, label: p || 'Keep in Inbox' }));

  return (
    <Stack>
      <TextInput label="Name" placeholder="e.g. Receipts" value={name} onChange={(e) => setName(e.currentTarget.value)} />
      <Select
        label="Applies to"
        value={accountId}
        onChange={(v) => setAccountId(v ?? 'all')}
        allowDeselect={false}
        data={[{ value: 'all', label: 'All accounts' }, ...accounts.map((x) => ({ value: String(x.id), label: x.email }))]}
      />

      <Text className="pm-eyebrow" mt={4}>
        When a new message
      </Text>
      <SegmentedControl
        value={c.match_all ? 'all' : 'any'}
        onChange={(v) => setC({ ...c, match_all: v === 'all' })}
        data={[
          { value: 'all', label: 'matches all' },
          { value: 'any', label: 'matches any' },
        ]}
      />
      <TextInput label="From contains" placeholder="stripe.com or a name" value={c.from ?? ''} onChange={(e) => setC({ ...c, from: e.currentTarget.value || null })} />
      <TextInput
        label="Sent to"
        placeholder="billing@yourdomain.com, *@yourdomain.com or a fragment"
        value={c.to ?? ''}
        onChange={(e) => setC({ ...c, to: e.currentTarget.value || null })}
      />
      <TextInput label="Subject contains" placeholder="invoice" value={c.subject ?? ''} onChange={(e) => setC({ ...c, subject: e.currentTarget.value || null })} />
      <TextInput label="Body contains" placeholder="unsubscribe" value={c.body ?? ''} onChange={(e) => setC({ ...c, body: e.currentTarget.value || null })} />
      <TextInput label="List-Id contains" placeholder="news.example.com" value={c.list_id ?? ''} onChange={(e) => setC({ ...c, list_id: e.currentTarget.value || null })} />
      <Group grow align="flex-end">
        <TextInput
          label="Header"
          placeholder="List-Id"
          value={c.header_name ?? ''}
          onChange={(e) => setC({ ...c, header_name: e.currentTarget.value || null })}
        />
        <TextInput
          label="Header contains"
          placeholder="optional value"
          value={c.header_contains ?? ''}
          onChange={(e) => setC({ ...c, header_contains: e.currentTarget.value || null })}
        />
      </Group>
      <TextInput
        label="Larger than (KB)"
        type="number"
        min={0}
        placeholder="e.g. 500"
        value={c.size_gt != null ? String(Math.round(c.size_gt / 1024)) : ''}
        onChange={(e) => {
          const n = Number(e.currentTarget.value);
          setC({ ...c, size_gt: Number.isFinite(n) && n > 0 ? Math.round(n * 1024) : null });
        }}
      />
      <Switch label="Has attachments" checked={!!c.has_attachment} onChange={(e) => setC({ ...c, has_attachment: e.currentTarget.checked ? true : null })} />
      <Switch label="Sent only to me" checked={!!c.to_me_only} onChange={(e) => setC({ ...c, to_me_only: e.currentTarget.checked ? true : null })} />
      <TextInput
        label="Regex"
        placeholder="invoice\s+\d+"
        description="Invalid patterns never match. Case-insensitive."
        value={c.regex ?? ''}
        onChange={(e) => setC({ ...c, regex: e.currentTarget.value || null })}
      />
      <Select
        label="Regex field"
        allowDeselect={false}
        value={c.regex_field ?? 'any'}
        onChange={(v) => setC({ ...c, regex_field: !v || v === 'any' ? null : v })}
        data={[
          { value: 'any', label: 'Subject, body, or from' },
          { value: 'subject', label: 'Subject only' },
          { value: 'body', label: 'Body text' },
          { value: 'from', label: 'From only' },
        ]}
      />

      <Text className="pm-eyebrow" mt={4}>
        Then
      </Text>
      <Select label="Move to folder" searchable value={a.move_to ?? ''} onChange={(v) => setA({ ...a, move_to: v || null })} data={folderOptions} />
      <Switch label="Mark as read" checked={a.mark_read} onChange={(e) => setA({ ...a, mark_read: e.currentTarget.checked })} />
      <Switch label="Star it" checked={a.star} onChange={(e) => setA({ ...a, star: e.currentTarget.checked })} />
      {labels.length > 0 && (
        <MultiSelect
          label="Apply labels"
          description="Matching mail gets these labels. None are removed."
          searchable
          clearable
          data={labels.map((l) => ({ value: String(l.id), label: l.name }))}
          value={(a.label_ids ?? []).map(String)}
          onChange={(vals) => setA({ ...a, label_ids: vals.map(Number).filter((n) => n > 0) })}
        />
      )}
      <Text fz={14} fw={500}>
        Notification
      </Text>
      <SegmentedControl
        value={a.notify ?? 'normal'}
        onChange={(v) => setA({ ...a, notify: v === 'normal' ? null : (v as 'never' | 'always') })}
        data={[
          { value: 'normal', label: 'Normal' },
          { value: 'never', label: 'Never' },
          { value: 'always', label: 'Always' },
        ]}
      />
      {hooks.length > 0 && (
        <Select
          label="Also send to webhook"
          clearable
          value={a.webhook_id ? String(a.webhook_id) : null}
          onChange={(v) => setA({ ...a, webhook_id: v ? Number(v) : null })}
          data={hooks.map((h) => ({ value: String(h.id), label: h.name }))}
        />
      )}
      <Switch label="Rule is on" checked={enabled} onChange={(e) => setEnabled(e.currentTarget.checked)} />
      <Button size="lg" onClick={save} loading={busy}>
        {rule ? 'Save' : 'Create rule'}
      </Button>
      {rule && (
        <Group grow>
          <Button variant="default" leftSection={<IconPlayerPlay size={16} />} onClick={runNow} disabled={busy}>
            Run on inbox now
          </Button>
          <Button variant="subtle" color="red" leftSection={<IconTrash size={16} />} onClick={remove}>
            Delete
          </Button>
        </Group>
      )}
    </Stack>
  );
}

// ============================================================== templates

export function TemplatesPage({ Page }: { Page: PageComp }) {
  const { data: templates = [] } = useTemplates();
  const [editing, setEditing] = useState<Template | 'new' | null>(null);
  return (
    <Page title="Templates" back action={<AddButton label="New" onClick={() => setEditing('new')} />}>
      {templates.length === 0 ? (
        <EmptyState
          icon={<IconTemplate size={28} stroke={1.5} />}
          title="No templates yet"
          text="Save answers you write often. Insert them from the composer, or save a draft as a template."
        />
      ) : (
        <RowGroup>
          {templates.map((t) => (
            <ListRow
              key={t.id}
              icon={<IconTemplate size={18} stroke={1.75} />}
              title={t.name}
              subtitle={t.subject || stripHtml(t.body).slice(0, 80) || 'Empty'}
              onClick={() => setEditing(t)}
            />
          ))}
        </RowGroup>
      )}
      <Sheet opened={editing !== null} onClose={() => setEditing(null)} title={editing === 'new' ? 'New template' : 'Edit template'}>
        {editing !== null && <TemplateForm template={editing === 'new' ? undefined : editing} onDone={() => setEditing(null)} />}
      </Sheet>
    </Page>
  );
}

const textToHtml = (t: string) =>
  t
    .split(/\n{2,}/)
    .map((p) => `<p>${p.replace(/&/g, '&amp;').replace(/</g, '&lt;').replace(/\n/g, '<br>')}</p>`)
    .join('');
const htmlToText = (h: string) =>
  new DOMParser()
    .parseFromString(h.replace(/<br\s*\/?>/gi, '\n').replace(/<\/p>/gi, '\n\n'), 'text/html')
    .body.textContent?.trim() ?? '';

function TemplateForm({ template, onDone }: { template?: Template; onDone: () => void }) {
  const qc = useQueryClient();
  const [name, setName] = useState(template?.name ?? '');
  const [subject, setSubject] = useState(template?.subject ?? '');
  const [body, setBody] = useState(htmlToText(template?.body ?? ''));
  const [busy, setBusy] = useState(false);
  const save = async () => {
    setBusy(true);
    try {
      const payload = { name, subject, body: textToHtml(body) };
      if (template) await api.put(`/templates/${template.id}`, payload);
      else await api.post('/templates', payload);
      await qc.invalidateQueries({ queryKey: ['templates'] });
      onDone();
    } catch (e) {
      err(e);
    } finally {
      setBusy(false);
    }
  };
  return (
    <Stack>
      <TextInput label="Name" placeholder="e.g. Thanks, will get back to you" value={name} onChange={(e) => setName(e.currentTarget.value)} />
      <TextInput label="Subject (optional)" value={subject} onChange={(e) => setSubject(e.currentTarget.value)} />
      <Textarea label="Text" autosize minRows={6} maxRows={16} value={body} onChange={(e) => setBody(e.currentTarget.value)} />
      <Button size="lg" onClick={save} loading={busy}>
        {template ? 'Save' : 'Create template'}
      </Button>
      {template && (
        <Button
          variant="subtle"
          color="red"
          leftSection={<IconTrash size={16} />}
          onClick={async () => {
            await api.del(`/templates/${template.id}`);
            qc.invalidateQueries({ queryKey: ['templates'] });
            onDone();
          }}
        >
          Delete template
        </Button>
      )}
    </Stack>
  );
}

// =============================================================== webhooks

export function WebhooksPage({ Page }: { Page: PageComp }) {
  const { data: hooks = [] } = useWebhooks();
  const [editing, setEditing] = useState<Webhook | 'new' | null>(null);
  const [secret, setSecret] = useState<string | null>(null);
  return (
    <Page title="Webhooks" back action={<AddButton label="New" onClick={() => setEditing('new')} />}>
      {hooks.length === 0 ? (
        <EmptyState
          icon={<IconWebhook size={28} stroke={1.5} />}
          title="Send new mail anywhere"
          text="Post new messages to a Discord channel, or to your own service as signed JSON."
        />
      ) : (
        <RowGroup footer="Name a webhook “rule: …” to fire it only from rules.">
          {hooks.map((h) => (
            <ListRow
              key={h.id}
              icon={h.kind === 'discord' ? <IconBrandDiscord size={18} stroke={1.75} /> : <IconWebhook size={18} stroke={1.75} />}
              title={
                <>
                  {h.name}
                  {!h.enabled && <Text span c="dimmed" fz={13}> · off</Text>}
                </>
              }
              subtitle={`${h.filter_to ? `mail to ${h.filter_to}` : 'all new mail'} · ${h.last_status ?? 'never sent'}`}
              onClick={() => setEditing(h)}
            />
          ))}
        </RowGroup>
      )}
      <Sheet opened={editing !== null} onClose={() => setEditing(null)} title={editing === 'new' ? 'New webhook' : 'Edit webhook'}>
        {editing !== null && (
          <WebhookForm
            hook={editing === 'new' ? undefined : editing}
            onDone={(s) => {
              setEditing(null);
              if (s) setSecret(s);
            }}
          />
        )}
      </Sheet>
      <Sheet opened={!!secret} onClose={() => setSecret(null)} title="Signing secret">
        <Stack>
          <Text fz={14} c="dimmed">
            Every request carries <Code>X-PeltyMail-Signature: sha256=…</Code>, an HMAC-SHA256 of the raw body with this secret. Copy it now, it won't be shown again.
          </Text>
          <Code block style={{ wordBreak: 'break-all' }}>
            {secret}
          </Code>
          <CopyButton value={secret ?? ''}>
            {({ copied, copy }) => (
              <Button size="lg" onClick={copy} leftSection={copied ? <IconCheck size={16} /> : <IconCopy size={16} />}>
                {copied ? 'Copied' : 'Copy secret'}
              </Button>
            )}
          </CopyButton>
        </Stack>
      </Sheet>
    </Page>
  );
}

function WebhookForm({ hook, onDone }: { hook?: Webhook; onDone: (secret?: string) => void }) {
  const qc = useQueryClient();
  const { data: accounts = [] } = useAccounts();
  const [kind, setKind] = useState<'discord' | 'json'>(hook?.kind ?? 'discord');
  const [name, setName] = useState(hook?.name ?? '');
  const [url, setUrl] = useState('');
  const [filter, setFilter] = useState(hook?.filter_to ?? '');
  const [accountId, setAccountId] = useState(hook?.account_id ? String(hook.account_id) : 'all');
  const [enabled, setEnabled] = useState(hook?.enabled ?? true);
  const [busy, setBusy] = useState(false);

  const save = async (rotate = false) => {
    setBusy(true);
    try {
      const body = { name, kind, url: url || null, filter_to: filter || null, account_id: accountId === 'all' ? null : Number(accountId), enabled, rotate_secret: rotate };
      const r = hook ? await api.put<{ secret: string | null }>(`/webhooks/${hook.id}`, body) : await api.post<{ secret: string | null }>('/webhooks', body);
      await qc.invalidateQueries({ queryKey: ['webhooks'] });
      onDone(r.secret ?? undefined);
    } catch (e) {
      err(e);
    } finally {
      setBusy(false);
    }
  };
  const test = async () => {
    if (!hook) return;
    setBusy(true);
    try {
      await api.post(`/webhooks/${hook.id}/test`);
      notifications.show({ message: 'Test delivered' });
    } catch (e) {
      err(e);
    } finally {
      setBusy(false);
      qc.invalidateQueries({ queryKey: ['webhooks'] });
    }
  };

  return (
    <Stack>
      {!hook && (
        <SegmentedControl
          value={kind}
          onChange={(v) => setKind(v as 'discord' | 'json')}
          data={[
            { value: 'discord', label: 'Discord' },
            { value: 'json', label: 'JSON (signed)' },
          ]}
        />
      )}
      <TextInput label="Name" placeholder={kind === 'discord' ? '#mail-alerts' : 'My service'} value={name} onChange={(e) => setName(e.currentTarget.value)} />
      <TextInput
        label="URL"
        placeholder={hook ? `${hook.url_hint} (leave empty to keep)` : kind === 'discord' ? 'https://discord.com/api/webhooks/…' : 'https://example.com/hooks/mail'}
        value={url}
        onChange={(e) => setUrl(e.currentTarget.value)}
        description={kind === 'discord' ? 'Channel settings → Integrations → Webhooks → Copy URL' : undefined}
      />
      <TextInput label="Only mail sent to (optional)" placeholder="alerts@yourdomain.com or *@yourdomain.com" value={filter} onChange={(e) => setFilter(e.currentTarget.value)} />
      <Select
        label="Account"
        value={accountId}
        onChange={(v) => setAccountId(v ?? 'all')}
        allowDeselect={false}
        data={[{ value: 'all', label: 'All accounts' }, ...accounts.map((x) => ({ value: String(x.id), label: x.email }))]}
      />
      <Switch label="Webhook is on" checked={enabled} onChange={(e) => setEnabled(e.currentTarget.checked)} />
      <Button size="lg" onClick={() => save()} loading={busy}>
        {hook ? 'Save' : 'Add webhook'}
      </Button>
      {hook && (
        <Group grow>
          <Button variant="default" onClick={test} disabled={busy}>
            Send test
          </Button>
          {hook.kind === 'json' && (
            <Button variant="default" onClick={() => save(true)} disabled={busy}>
              New secret
            </Button>
          )}
          <Button
            variant="subtle"
            color="red"
            onClick={async () => {
              await api.del(`/webhooks/${hook.id}`);
              qc.invalidateQueries({ queryKey: ['webhooks'] });
              onDone();
            }}
          >
            Delete
          </Button>
        </Group>
      )}
    </Stack>
  );
}

// =============================================================== contacts

export function ContactsPage({ Page }: { Page: PageComp }) {
  const { data: contacts = [] } = useContacts();
  const [q, setQ] = useState('');
  const [editing, setEditing] = useState<ContactInfo | 'new' | null>(null);
  const shown = contacts.filter((c) => !q || c.email.includes(q.toLowerCase()) || (c.name ?? '').toLowerCase().includes(q.toLowerCase()));
  return (
    <Page title="Contacts" back action={<AddButton label="New" onClick={() => setEditing('new')} />}>
      <TextInput placeholder="Search contacts" value={q} onChange={(e) => setQ(e.currentTarget.value)} radius="xl" size="md" />
      {shown.length === 0 ? (
        <EmptyState icon={<IconUser size={28} stroke={1.5} />} title={q ? 'No matches' : 'No contacts yet'} text="People you write to are added automatically." />
      ) : (
        <RowGroup footer={`${contacts.length} contacts · learned from mail you send`}>
          {shown.map((c) => (
            <ListRow
              key={c.id}
              icon={<Avatar addr={{ name: c.name, address: c.email }} size={36} />}
              title={c.name || c.email}
              subtitle={c.name ? c.email : `${c.times} message${c.times === 1 ? '' : 's'}`}
              onClick={() => setEditing(c)}
            />
          ))}
        </RowGroup>
      )}
      <Sheet opened={editing !== null} onClose={() => setEditing(null)} title={editing === 'new' ? 'New contact' : 'Edit contact'}>
        {editing !== null && <ContactForm contact={editing === 'new' ? undefined : editing} onDone={() => setEditing(null)} />}
      </Sheet>
    </Page>
  );
}

function ContactForm({ contact, onDone }: { contact?: ContactInfo; onDone: () => void }) {
  const qc = useQueryClient();
  const [email, setEmail] = useState(contact?.email ?? '');
  const [name, setName] = useState(contact?.name ?? '');
  useEffect(() => setEmail(contact?.email ?? ''), [contact]);
  const save = async () => {
    try {
      if (contact) await api.put(`/contacts/${contact.id}`, { email, name });
      else await api.post('/contacts', { email, name });
      await qc.invalidateQueries({ queryKey: ['contacts'] });
      onDone();
    } catch (e) {
      err(e);
    }
  };
  return (
    <Stack>
      <TextInput label="Name" value={name} onChange={(e) => setName(e.currentTarget.value)} />
      <TextInput label="Email" value={email} onChange={(e) => setEmail(e.currentTarget.value)} autoCapitalize="none" />
      <Button size="lg" onClick={save}>
        {contact ? 'Save' : 'Add contact'}
      </Button>
      {contact && (
        <Button
          variant="subtle"
          color="red"
          onClick={async () => {
            await api.del(`/contacts/${contact.id}`);
            qc.invalidateQueries({ queryKey: ['contacts'] });
            onDone();
          }}
        >
          Delete contact
        </Button>
      )}
    </Stack>
  );
}

// =============================================================== api keys

interface ApiKeyInfo {
  id: number;
  name: string;
  prefix: string;
  scopes: string[];
  last_used: number | null;
  created_at: number;
}

const SCOPE_INFO: Record<string, string> = { read: 'Read mail, folders and contacts', send: 'Send mail', write: 'Move, flag, archive and snooze' };

export function ApiKeysPage({ Page }: { Page: PageComp }) {
  const appName = useAppName();
  const qc = useQueryClient();
  const { data: keys = [] } = useQuery({ queryKey: ['api-keys'], queryFn: () => api.get<ApiKeyInfo[]>('/keys') });
  const [creating, setCreating] = useState(false);
  const [name, setName] = useState('');
  const [scopes, setScopes] = useState<string[]>(['read']);
  const [shown, setShown] = useState<string | null>(null);
  const [chatgptKey, setChatgptKey] = useState<string | null>(null);
  const [chatgptBusy, setChatgptBusy] = useState(false);
  const origin = appServer ?? window.location.origin;
  const openapiUrl = `${origin}/api/v1/openapi.json`;
  const mcpUrl = `${origin}/api/v1/mcp`;

  const create = async () => {
    try {
      const r = await api.post<{ key: string }>('/keys', { name, scopes });
      setCreating(false);
      setName('');
      setShown(r.key);
      qc.invalidateQueries({ queryKey: ['api-keys'] });
    } catch (e) {
      err(e);
    }
  };

  const setupChatgpt = async () => {
    setChatgptBusy(true);
    try {
      const r = await api.post<{ key: string }>('/keys', {
        name: 'ChatGPT',
        scopes: ['read', 'send', 'write'],
      });
      setChatgptKey(r.key);
      qc.invalidateQueries({ queryKey: ['api-keys'] });
    } catch (e) {
      err(e);
    } finally {
      setChatgptBusy(false);
    }
  };

  const mcpSnippet = `{
  "mcpServers": {
    "peltymail": {
      "url": "${mcpUrl}",
      "headers": {
        "Authorization": "Bearer ${chatgptKey || 'pm_YOUR_KEY'}"
      }
    }
  }
}`;

  return (
    <Page title="API keys" back action={<AddButton label="New key" onClick={() => setCreating(true)} />}>
      <div className="pm-card" style={{ padding: 18, marginBottom: 16 }}>
        <Text fw={700} fz={18} mb={4}>
          Connect ChatGPT
        </Text>
        <Text fz={14} c="dimmed" mb={14}>
          Three taps. ChatGPT can then read, search, and send mail from {appName}.
        </Text>
        {!chatgptKey ? (
          <Button size="lg" fullWidth loading={chatgptBusy} onClick={setupChatgpt}>
            1. Create ChatGPT key
          </Button>
        ) : (
          <Stack gap={12}>
            <div>
              <Text fz={13} fw={600} mb={4}>
                1. Your key (copy once)
              </Text>
              <Group gap={8} wrap="nowrap">
                <Code style={{ flex: 1, wordBreak: 'break-all', fontSize: 12 }}>{chatgptKey}</Code>
                <CopyButton value={chatgptKey}>
                  {({ copied, copy }) => (
                    <Button size="compact-sm" variant="light" onClick={copy}>
                      {copied ? 'Copied' : 'Copy'}
                    </Button>
                  )}
                </CopyButton>
              </Group>
            </div>
            <div>
              <Text fz={13} fw={600} mb={4}>
                2. Schema URL
              </Text>
              <Group gap={8} wrap="nowrap">
                <Code style={{ flex: 1, wordBreak: 'break-all', fontSize: 12 }}>{openapiUrl}</Code>
                <CopyButton value={openapiUrl}>
                  {({ copied, copy }) => (
                    <Button size="compact-sm" variant="light" onClick={copy}>
                      {copied ? 'Copied' : 'Copy'}
                    </Button>
                  )}
                </CopyButton>
              </Group>
            </div>
            <Text fz={14} lh={1.45}>
              <Text span fw={600}>
                3. In ChatGPT
              </Text>
              : Create a GPT → Configure → Actions → Import from URL (paste schema) → Authentication = API Key → Auth Type = Custom → Header Name ={' '}
              <Code>X-Api-Key</Code> → paste your key → Save.
            </Text>
            <Text fz={13} c="dimmed">
              Then ask things like “what’s unread in my inbox?” or “reply to Cassian saying I’ll be late.”
            </Text>
          </Stack>
        )}
      </div>

      {keys.length === 0 ? (
        <EmptyState icon={<IconWebhook size={28} stroke={1.5} />} title="No other keys" text={`Scripts, n8n, Cursor and Claude use keys too.`} />
      ) : (
        <RowGroup title="Your keys">
          {keys.map((k) => (
            <ListRow
              key={k.id}
              icon={<IconWebhook size={18} stroke={1.75} />}
              title={k.name}
              subtitle={`${k.prefix}… · ${k.scopes.join(', ')} · ${k.last_used ? `used ${new Date(k.last_used * 1000).toLocaleDateString()}` : 'never used'}`}
              chevron={false}
              right={
                <ActionIcon
                  variant="subtle"
                  color="red"
                  aria-label="Revoke"
                  onClick={() =>
                    modals.openConfirmModal({
                      title: `Revoke “${k.name}”?`,
                      children: <Text fz={14}>Anything using this key stops working right away.</Text>,
                      labels: { confirm: 'Revoke', cancel: 'Cancel' },
                      confirmProps: { color: 'red' },
                      onConfirm: async () => {
                        await api.del(`/keys/${k.id}`);
                        qc.invalidateQueries({ queryKey: ['api-keys'] });
                      },
                    })
                  }
                >
                  <IconTrash size={16} />
                </ActionIcon>
              }
            />
          ))}
        </RowGroup>
      )}

      <div className="pm-card" style={{ padding: 18, marginTop: 16 }}>
        <Group justify="space-between" align="flex-start" mb={6}>
          <div>
            <Text fw={600}>Cursor / Claude (MCP)</Text>
            <Text fz={13} c="dimmed" mt={2}>
              Paste into your MCP config. Use a key with the scopes you need.
            </Text>
          </div>
          <CopyButton value={mcpSnippet}>
            {({ copied, copy }) => (
              <Button size="compact-sm" variant="light" onClick={copy} leftSection={copied ? <IconCheck size={14} /> : <IconCopy size={14} />}>
                {copied ? 'Copied' : 'Copy'}
              </Button>
            )}
          </CopyButton>
        </Group>
        <Code block style={{ fontSize: 12, whiteSpace: 'pre-wrap', wordBreak: 'break-all' }}>
          {mcpSnippet}
        </Code>
      </div>

      <Sheet opened={creating} onClose={() => setCreating(false)} title="New API key">
        <Stack>
          <TextInput label="Name" placeholder="e.g. n8n" value={name} onChange={(e) => setName(e.currentTarget.value)} />
          <Text fz={14} fw={500}>
            Permissions
          </Text>
          {Object.entries(SCOPE_INFO).map(([s, label]) => (
            <Switch
              key={s}
              label={label}
              checked={scopes.includes(s)}
              onChange={(e) => setScopes(e.currentTarget.checked ? [...scopes, s] : scopes.filter((x) => x !== s))}
            />
          ))}
          <Button size="lg" onClick={create} disabled={scopes.length === 0}>
            Create key
          </Button>
        </Stack>
      </Sheet>
      <Sheet opened={!!shown} onClose={() => setShown(null)} title="Your new API key">
        <Stack>
          <Text fz={14} c="dimmed">
            Copy it now. For your safety it won't be shown again.
          </Text>
          <Code block style={{ wordBreak: 'break-all' }}>
            {shown}
          </Code>
          <CopyButton value={shown ?? ''}>
            {({ copied, copy }) => (
              <Button size="lg" onClick={copy} leftSection={copied ? <IconCheck size={16} /> : <IconCopy size={16} />}>
                {copied ? 'Copied' : 'Copy key'}
              </Button>
            )}
          </CopyButton>
        </Stack>
      </Sheet>
    </Page>
  );
}

// ========================================================== import/export

export function DataPage({ Page }: { Page: PageComp }) {
  const { data: accounts = [] } = useAccounts();
  const [accountId, setAccountId] = useState<string | null>(null);
  const acc = accountId ?? (accounts[0] ? String(accounts[0].id) : null);
  const { data: folders = [] } = useFolders(acc ? Number(acc) : undefined);
  const [folder, setFolder] = useState('INBOX');
  const [target, setTarget] = useState('Imported');
  const [busy, setBusy] = useState(false);
  const qc = useQueryClient();

  const doImport = async (f: File | undefined) => {
    if (!f || !acc) return;
    setBusy(true);
    try {
      const res = await fetch(`/api/accounts/${acc}/import?folder=${encodeURIComponent(target || 'Imported')}`, { method: 'POST', credentials: 'same-origin', body: f });
      const d = await res.json();
      if (!res.ok) throw new Error(d?.error || 'Import failed');
      notifications.show({ message: `Imported ${d.imported} of ${d.total} message${d.total === 1 ? '' : 's'} into ${d.folder}` });
      qc.invalidateQueries({ queryKey: ['folders'] });
    } catch (e) {
      err(e);
    } finally {
      setBusy(false);
    }
  };

  return (
    <Page title="Import & export" back>
      <Select
        label="Account"
        value={acc}
        onChange={setAccountId}
        allowDeselect={false}
        data={accounts.map((a) => ({ value: String(a.id), label: a.email }))}
      />
      <RowGroup title="Export" footer="Downloads a standard .mbox file. Thunderbird, Apple Mail and most other apps can open it.">
        <Stack p={16} gap={12}>
          <Select label="Folder" value={folder} onChange={(v) => setFolder(v ?? 'INBOX')} data={folders.map((f) => f.path)} searchable allowDeselect={false} />
          <Button component="a" href={acc ? `/api/accounts/${acc}/export?folder=${encodeURIComponent(folder)}` : undefined} size="md">
            Download {folder}.mbox
          </Button>
        </Stack>
      </RowGroup>
      <RowGroup title="Import" footer="Upload one .eml message or a whole .mbox file. Messages keep their dates and land marked as read.">
        <Stack p={16} gap={12}>
          <TextInput label="Into folder" value={target} onChange={(e) => setTarget(e.currentTarget.value)} description="Created if it doesn't exist" />
          <FileButton onChange={(f) => doImport(f ?? undefined)} accept=".eml,.mbox,message/rfc822,application/mbox">
            {(props) => (
              <Button {...props} variant="default" size="md" loading={busy}>
                Choose .eml or .mbox file
              </Button>
            )}
          </FileButton>
        </Stack>
      </RowGroup>
    </Page>
  );
}
