import { useEffect, useState } from 'react';
import { Button, Checkbox, Group, PasswordInput, Select, Stack, Switch, Text, TextInput, Textarea } from '@mantine/core';
import { notifications } from '@mantine/notifications';
import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query';
import { IconNote, IconPlus, IconRefresh, IconTrash } from '@tabler/icons-react';
import dayjs from 'dayjs';
import { modals } from '@mantine/modals';
import { api } from '../lib/api';
import { exchangeLogins, useAccounts } from '../hooks/data';
import { AppFrame } from '../components/Shell';
import { Circle, Group as RowGroup, ListRow, Sheet } from '../components/ui';

type Kind = 'tasks' | 'memos';

type TaskList = {
  id: number;
  kind: Kind;
  name: string;
  color: string;
  source: string;
  external_url?: string | null;
  external_id?: string | null;
  account_id?: number | null;
  has_auth?: boolean;
};

type Task = {
  id: number;
  list_id: number;
  title: string;
  notes?: string | null;
  /** Unix seconds at UTC midnight of the due day. */
  due_at?: number | null;
  completed: boolean;
  completed_at?: number | null;
  priority: number;
  updated_at: number;
};

type Memo = {
  id: number;
  list_id: number;
  title: string;
  body?: string | null;
  updated_at: number;
};

type SyncResult = { synced: number; removed?: number; message: string };

const SOURCE_LABEL: Record<string, string> = {
  local: 'On this server',
  caldav: 'CalDAV',
  google: 'Google Tasks',
  microsoft: 'Microsoft To Do',
  exchange: 'Exchange',
};

// Due dates are whole days, stored at UTC midnight so they don't shift between time zones.
const dueToInput = (ts?: number | null) => (ts ? new Date(ts * 1000).toISOString().slice(0, 10) : '');
const inputToDue = (v: string) => {
  const m = /^(\d{4})-(\d{2})-(\d{2})$/.exec(v);
  return m ? Date.UTC(Number(m[1]), Number(m[2]) - 1, Number(m[3])) / 1000 : null;
};
const dueLabel = (ts: number) => {
  const day = dayjs(dueToInput(ts));
  const diff = day.diff(dayjs().startOf('day'), 'day');
  if (diff === 0) return 'Today';
  if (diff === 1) return 'Tomorrow';
  if (diff === -1) return 'Yesterday';
  return day.format(day.year() === dayjs().year() ? 'ddd D MMM' : 'D MMM YYYY');
};
const isOverdue = (t: Task) => !t.completed && !!t.due_at && dayjs(dueToInput(t.due_at)).isBefore(dayjs().startOf('day'));

const PRIORITIES = [
  { value: '0', label: 'None' },
  { value: '9', label: 'Low' },
  { value: '5', label: 'Medium' },
  { value: '1', label: 'High' },
];
const priorityLabel = (p: number) => (p === 0 ? null : p <= 4 ? 'High' : p === 5 ? 'Medium' : 'Low');

function useLists(kind: Kind) {
  return useQuery({
    queryKey: ['task-lists', kind],
    queryFn: () => api.get<TaskList[]>(`/task-lists?kind=${kind}`),
  });
}

/** List chips plus the sync / add-list / delete-list controls shared by both pages. */
function ListBar({
  kind,
  lists,
  activeId,
  onPick,
}: {
  kind: Kind;
  lists: TaskList[];
  activeId: number | null;
  onPick: (id: number) => void;
}) {
  return (
    <Group gap={8} mb={12}>
      {lists.map((l) => (
        <Button
          key={l.id}
          size="compact-sm"
          variant={l.id === activeId ? 'filled' : 'default'}
          onClick={() => onPick(l.id)}
          leftSection={<span style={{ width: 8, height: 8, borderRadius: 99, background: l.color }} />}
        >
          {l.name}
          {l.source !== 'local' ? ` · ${SOURCE_LABEL[l.source] ?? l.source}` : ''}
        </Button>
      ))}
      {lists.length === 0 && (
        <Text c="dimmed" size="sm">
          No {kind === 'tasks' ? 'task' : 'memo'} lists yet
        </Text>
      )}
    </Group>
  );
}

function useSync(kind: Kind, activeId: number | null) {
  const qc = useQueryClient();
  return useMutation({
    mutationFn: () => api.post<SyncResult>(`/task-lists/${activeId}/sync`),
    onSuccess: (r) => {
      qc.invalidateQueries({ queryKey: [kind] });
      notifications.show({ message: r.message || `Synced ${r.synced}` });
    },
    onError: (e: Error) => notifications.show({ color: 'red', message: e.message }),
  });
}

const askConfirm = (title: string, text: string, label: string) =>
  new Promise<boolean>((done) =>
    modals.openConfirmModal({
      title,
      centered: true,
      children: (
        <Text fz={14} c="dimmed">
          {text}
        </Text>
      ),
      labels: { confirm: label, cancel: 'Cancel' },
      confirmProps: { color: 'red' },
      onConfirm: () => done(true),
      onCancel: () => done(false),
    }),
  );

async function removeList(kind: Kind, list: TaskList, qc: ReturnType<typeof useQueryClient>, after: () => void) {
  const what = list.source === 'local' ? `and everything in it` : `from PeltyMail (nothing is deleted on ${SOURCE_LABEL[list.source] ?? list.source})`;
  if (!(await askConfirm(`Remove “${list.name}”?`, `This removes it ${what}.`, 'Remove'))) return;
  try {
    await api.del(`/task-lists/${list.id}`);
    qc.invalidateQueries({ queryKey: ['task-lists', kind] });
    after();
  } catch (e) {
    notifications.show({ color: 'red', message: (e as Error).message });
  }
}

// ------------------------------------------------------------------ tasks

export function TasksPage() {
  const qc = useQueryClient();
  const { data: lists = [] } = useLists('tasks');
  const [listId, setListId] = useState<number | null>(null);
  const active = lists.find((l) => l.id === listId) ?? lists[0] ?? null;
  const activeId = active?.id ?? null;
  const [showDone, setShowDone] = useState(false);
  const [quick, setQuick] = useState('');
  const [edit, setEdit] = useState<(Partial<Task> & { open: boolean }) | { open: false }>({ open: false });
  const [listOpen, setListOpen] = useState(false);

  const { data: tasks = [] } = useQuery({
    queryKey: ['tasks', activeId],
    enabled: !!activeId,
    queryFn: () => api.get<Task[]>(`/task-lists/${activeId}/tasks`),
  });
  const sync = useSync('tasks', activeId);

  // dated tasks first (soonest on top), then undated by most recently touched
  const open = tasks
    .filter((t) => !t.completed)
    .sort((a, b) => (a.due_at ?? Infinity) - (b.due_at ?? Infinity) || b.updated_at - a.updated_at);
  const done = tasks.filter((t) => t.completed).sort((a, b) => (b.completed_at ?? 0) - (a.completed_at ?? 0));

  const put = useMutation({
    mutationFn: async (t: Partial<Task>) => {
      const body = {
        title: (t.title ?? '').trim(),
        notes: t.notes || null,
        due_at: t.due_at ?? null,
        completed: !!t.completed,
        priority: t.priority ?? 0,
      };
      if (!body.title) throw new Error('Title required');
      if (t.id) return api.put<Task>(`/tasks/${t.id}`, body);
      return api.post<Task>(`/task-lists/${activeId}/tasks`, body);
    },
    onSuccess: () => qc.invalidateQueries({ queryKey: ['tasks', activeId] }),
    onError: (e: Error) => notifications.show({ color: 'red', message: e.message }),
  });

  const toggle = (t: Task) => {
    // optimistic: tick first, then let the server (and remote) catch up
    qc.setQueryData<Task[]>(['tasks', activeId], (xs) => xs?.map((x) => (x.id === t.id ? { ...x, completed: !t.completed } : x)));
    put.mutate({ ...t, completed: !t.completed });
  };

  const addQuick = async () => {
    const title = quick.trim();
    if (!title || !activeId) return;
    setQuick('');
    put.mutate({ title });
  };

  const row = (t: Task) => (
    <div key={t.id} className="pm-listrow pm-task-row" data-done={t.completed || undefined}>
      <Checkbox
        radius="xl"
        size="md"
        checked={t.completed}
        onChange={() => toggle(t)}
        aria-label={t.completed ? `Mark “${t.title}” as not done` : `Mark “${t.title}” as done`}
        color={active?.color}
      />
      <button type="button" className="pm-task-main" onClick={() => setEdit({ open: true, ...t })}>
        <Text className="pm-listrow-title pm-task-title" truncate>
          {t.title}
        </Text>
        {(t.due_at || t.notes || priorityLabel(t.priority)) && (
          <Text className="pm-listrow-sub" truncate>
            {[
              t.due_at ? (
                <span key="due" style={isOverdue(t) ? { color: '#ff453a', fontWeight: 500 } : undefined}>
                  {dueLabel(t.due_at)}
                </span>
              ) : null,
              priorityLabel(t.priority) ? <span key="p">{`${priorityLabel(t.priority)} priority`}</span> : null,
              t.notes ? <span key="n">{t.notes.split('\n')[0]}</span> : null,
            ]
              .filter(Boolean)
              .flatMap((x, i) => (i ? [<span key={`s${i}`}> · </span>, x] : [x]))}
          </Text>
        )}
      </button>
    </div>
  );

  const editing = edit.open ? edit : null;

  return (
    <AppFrame>
      <div className="pm-settings-page pm-prefs-page">
        <header className="pm-prefs-head">
          <h1 className="pm-prefs-title">Tasks</h1>
          <Group gap={8}>
            <Circle label="Sync" onClick={() => activeId && sync.mutate()} disabled={!activeId || active?.source === 'local' || sync.isPending}>
              <IconRefresh size={18} />
            </Circle>
            <Circle label="Add list" onClick={() => setListOpen(true)}>
              <IconPlus size={18} />
            </Circle>
            <Circle label="New task" primary onClick={() => activeId && setEdit({ open: true, title: '', priority: 0 })} disabled={!activeId}>
              <IconPlus size={18} />
            </Circle>
          </Group>
        </header>

        <ListBar kind="tasks" lists={lists} activeId={activeId} onPick={setListId} />

        <form
          onSubmit={(e) => {
            e.preventDefault();
            addQuick();
          }}
        >
          <TextInput
            placeholder={active ? `Add a task to ${active.name}` : 'Add a task'}
            mb={16}
            value={quick}
            disabled={!activeId}
            onChange={(e) => setQuick(e.currentTarget.value)}
            leftSection={<IconPlus size={16} />}
          />
        </form>

        <RowGroup title="To do" footer={open.length ? `${open.length} open` : undefined}>
          {open.map(row)}
          {open.length === 0 && <ListRow title="Nothing to do" subtitle="Add a task above, or sync a list" chevron={false} />}
        </RowGroup>

        {done.length > 0 && (
          <>
            <Switch
              mb={12}
              mt={4}
              label={`Show completed (${done.length})`}
              checked={showDone}
              onChange={(e) => setShowDone(e.currentTarget.checked)}
            />
            {showDone && <RowGroup title="Completed">{done.map(row)}</RowGroup>}
          </>
        )}

        {active && <ListInfo list={active} onRemove={() => removeList('tasks', active, qc, () => setListId(null))} />}
      </div>

      <Sheet opened={!!editing} onClose={() => setEdit({ open: false })} title={editing?.id ? 'Edit task' : 'New task'}>
        {editing && (
          <Stack>
            <TextInput
              label="Title"
              data-autofocus
              value={editing.title ?? ''}
              onChange={(e) => setEdit({ ...editing, title: e.currentTarget.value })}
            />
            <Textarea
              label="Notes"
              autosize
              minRows={2}
              maxRows={10}
              value={editing.notes ?? ''}
              onChange={(e) => setEdit({ ...editing, notes: e.currentTarget.value })}
            />
            <Group grow align="flex-start">
              <TextInput
                label="Due"
                type="date"
                value={dueToInput(editing.due_at)}
                onChange={(e) => setEdit({ ...editing, due_at: inputToDue(e.currentTarget.value) })}
              />
              <Select
                label="Priority"
                data={PRIORITIES}
                value={String(editing.priority && editing.priority <= 4 ? 1 : editing.priority && editing.priority >= 6 ? 9 : (editing.priority ?? 0))}
                onChange={(v) => setEdit({ ...editing, priority: Number(v ?? 0) })}
                allowDeselect={false}
                disabled={active?.source === 'google'}
                description={active?.source === 'google' ? 'Google Tasks has no priority' : undefined}
              />
            </Group>
            {editing.id ? (
              <Checkbox
                label="Completed"
                checked={!!editing.completed}
                onChange={(e) => setEdit({ ...editing, completed: e.currentTarget.checked })}
              />
            ) : null}
            <Button
              size="lg"
              fullWidth
              loading={put.isPending}
              onClick={() =>
                put.mutate(editing, {
                  onSuccess: () => setEdit({ open: false }),
                })
              }
            >
              Save
            </Button>
            {editing.id ? (
              <Button
                size="lg"
                fullWidth
                variant="default"
                color="red"
                leftSection={<IconTrash size={16} />}
                onClick={async () => {
                  try {
                    await api.del(`/tasks/${editing.id}`);
                    qc.invalidateQueries({ queryKey: ['tasks', activeId] });
                    setEdit({ open: false });
                  } catch (e) {
                    notifications.show({ color: 'red', message: (e as Error).message });
                  }
                }}
              >
                Delete
              </Button>
            ) : null}
          </Stack>
        )}
      </Sheet>

      <AddListSheet
        kind="tasks"
        opened={listOpen}
        onClose={() => setListOpen(false)}
        onCreated={(l) => {
          setListId(l.id);
          qc.invalidateQueries({ queryKey: ['tasks', l.id] });
        }}
      />
    </AppFrame>
  );
}

// ------------------------------------------------------------------ memos

export function MemosPage() {
  const qc = useQueryClient();
  const { data: lists = [] } = useLists('memos');
  const [listId, setListId] = useState<number | null>(null);
  const active = lists.find((l) => l.id === listId) ?? lists[0] ?? null;
  const activeId = active?.id ?? null;
  const [q, setQ] = useState('');
  const [edit, setEdit] = useState<(Partial<Memo> & { open: true }) | { open: false }>({ open: false });
  const [listOpen, setListOpen] = useState(false);

  const { data: memos = [] } = useQuery({
    queryKey: ['memos', activeId],
    enabled: !!activeId,
    queryFn: () => api.get<Memo[]>(`/task-lists/${activeId}/memos`),
  });
  const sync = useSync('memos', activeId);
  const needle = q.trim().toLowerCase();
  const shown = needle ? memos.filter((m) => `${m.title}\n${m.body ?? ''}`.toLowerCase().includes(needle)) : memos;

  const save = useMutation({
    mutationFn: async (m: Partial<Memo>) => {
      const body = { title: (m.title ?? '').trim(), body: m.body || null };
      if (!body.title && !body.body?.trim()) throw new Error('Write something first');
      if (m.id) return api.put<Memo>(`/memos/${m.id}`, body);
      return api.post<Memo>(`/task-lists/${activeId}/memos`, body);
    },
    onSuccess: () => {
      qc.invalidateQueries({ queryKey: ['memos', activeId] });
      setEdit({ open: false });
    },
    onError: (e: Error) => notifications.show({ color: 'red', message: e.message }),
  });

  const editing = edit.open ? edit : null;

  return (
    <AppFrame>
      <div className="pm-settings-page pm-prefs-page">
        <header className="pm-prefs-head">
          <h1 className="pm-prefs-title">Memos</h1>
          <Group gap={8}>
            <Circle label="Sync" onClick={() => activeId && sync.mutate()} disabled={!activeId || active?.source === 'local' || sync.isPending}>
              <IconRefresh size={18} />
            </Circle>
            <Circle label="Add list" onClick={() => setListOpen(true)}>
              <IconPlus size={18} />
            </Circle>
            <Circle label="New memo" primary onClick={() => activeId && setEdit({ open: true, title: '', body: '' })} disabled={!activeId}>
              <IconPlus size={18} />
            </Circle>
          </Group>
        </header>

        <ListBar kind="memos" lists={lists} activeId={activeId} onPick={setListId} />

        <TextInput placeholder="Search memos" mb={16} value={q} onChange={(e) => setQ(e.currentTarget.value)} />

        <RowGroup footer={memos.length ? `${memos.length} memo${memos.length === 1 ? '' : 's'}` : undefined}>
          {shown.map((m) => (
            <ListRow
              key={m.id}
              tint={active?.color ?? '#ff9f0a'}
              icon={<IconNote size={17} stroke={1.75} color="#fff" />}
              title={m.title}
              subtitle={[dayjs.unix(m.updated_at).format('D MMM YYYY'), bodyPreview(m)].filter(Boolean).join(' · ')}
              onClick={() => setEdit({ open: true, ...m })}
            />
          ))}
          {shown.length === 0 && (
            <ListRow title={needle ? 'No matching memos' : 'No memos yet'} subtitle={needle ? undefined : 'Jot something down, or sync a list'} chevron={false} />
          )}
        </RowGroup>

        {active && <ListInfo list={active} onRemove={() => removeList('memos', active, qc, () => setListId(null))} />}
      </div>

      <Sheet opened={!!editing} onClose={() => setEdit({ open: false })} title={editing?.id ? 'Edit memo' : 'New memo'}>
        {editing && (
          <Stack>
            <TextInput
              label="Title"
              placeholder="Uses the first line if empty"
              value={editing.title ?? ''}
              onChange={(e) => setEdit({ ...editing, title: e.currentTarget.value })}
            />
            <Textarea
              label="Memo"
              data-autofocus
              autosize
              minRows={6}
              maxRows={18}
              value={editing.body ?? ''}
              onChange={(e) => setEdit({ ...editing, body: e.currentTarget.value })}
            />
            <Button size="lg" fullWidth loading={save.isPending} onClick={() => save.mutate(editing)}>
              Save
            </Button>
            {editing.id ? (
              <Button
                size="lg"
                fullWidth
                variant="default"
                color="red"
                leftSection={<IconTrash size={16} />}
                onClick={async () => {
                  try {
                    await api.del(`/memos/${editing.id}`);
                    qc.invalidateQueries({ queryKey: ['memos', activeId] });
                    setEdit({ open: false });
                  } catch (e) {
                    notifications.show({ color: 'red', message: (e as Error).message });
                  }
                }}
              >
                Delete
              </Button>
            ) : null}
          </Stack>
        )}
      </Sheet>

      <AddListSheet
        kind="memos"
        opened={listOpen}
        onClose={() => setListOpen(false)}
        onCreated={(l) => {
          setListId(l.id);
          qc.invalidateQueries({ queryKey: ['memos', l.id] });
        }}
      />
    </AppFrame>
  );
}

function bodyPreview(m: Memo) {
  const lines = (m.body ?? '').split('\n').map((l) => l.trim()).filter(Boolean);
  // the title is usually the first line of the body; skip it in the preview
  if (lines[0] === m.title) lines.shift();
  return lines[0] ?? '';
}

// ------------------------------------------------------------------ shared

function ListInfo({ list, onRemove }: { list: TaskList; onRemove: () => void }) {
  const { data: accounts = [] } = useAccounts();
  const acct = list.account_id ? accounts.find((a) => a.id === list.account_id)?.email : null;
  return (
    <div style={{ marginTop: 24 }}>
    <RowGroup title="This list">
      <ListRow
        title={SOURCE_LABEL[list.source] ?? list.source}
        subtitle={acct || list.external_url || (list.source === 'local' ? 'Stored in PeltyMail only' : undefined)}
        chevron={false}
      />
      <ListRow title="Remove list" danger onClick={onRemove} chevron={false} />
    </RowGroup>
    </div>
  );
}

type RemoteList = { id: string; name: string; default: boolean };

function AddListSheet({
  kind,
  opened,
  onClose,
  onCreated,
}: {
  kind: Kind;
  opened: boolean;
  onClose: () => void;
  onCreated: (l: TaskList) => void;
}) {
  const qc = useQueryClient();
  const { data: accounts = [] } = useAccounts();
  const passwordAccounts = exchangeLogins(accounts);
  const blank = { name: '', source: 'local', external_url: '', external_id: '', auth_user: '', auth_pass: '', account_id: '' };
  const [form, setForm] = useState(blank);
  const [adding, setAdding] = useState(false);
  const oauth = form.source === 'google' || form.source === 'microsoft';
  const oauthAccounts = accounts.filter((a) => a.auth_type === form.source);

  const sources = [
    { value: 'local', label: 'On this server' },
    { value: 'caldav', label: kind === 'tasks' ? 'CalDAV (Nextcloud, Fastmail, iCloud…)' : 'CalDAV (journal)' },
    ...(kind === 'tasks'
      ? [
          { value: 'google', label: 'Google Tasks' },
          { value: 'microsoft', label: 'Microsoft To Do' },
        ]
      : []),
    { value: 'exchange', label: kind === 'tasks' ? 'Exchange Server tasks' : 'Exchange Server notes' },
  ];

  const remote = useQuery({
    queryKey: ['task-lists-remote', form.account_id],
    enabled: opened && oauth && !!form.account_id,
    retry: false,
    queryFn: () => api.get<RemoteList[]>(`/task-lists/remote?account_id=${form.account_id}`),
  });
  useEffect(() => {
    if (!opened) setForm(blank);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [opened]);

  const submit = async () => {
    setAdding(true);
    try {
      const exchange = form.source === 'exchange';
      const ownLogin = form.source === 'caldav' || (exchange && form.account_id === 'manual');
      if (form.source === 'local' && !form.name.trim()) throw new Error('Name required');
      if (form.source === 'caldav' && !form.external_url.trim()) throw new Error('Enter the CalDAV collection URL');
      if (oauth && !form.account_id) throw new Error(`Choose a ${form.source === 'google' ? 'Google' : 'Microsoft'} mailbox`);
      if (exchange && ownLogin && (!form.auth_user.trim() || !form.auth_pass)) {
        throw new Error('Choose an Exchange mailbox or enter a username and password');
      }
      const created = await api.post<TaskList>('/task-lists', {
        kind,
        name: form.name.trim() || null,
        source: form.source,
        color: exchange ? (kind === 'tasks' ? '#0078d4' : '#ffb900') : kind === 'tasks' ? '#0a84ff' : '#ff9f0a',
        external_url: form.source === 'caldav' || exchange ? form.external_url.trim() || null : null,
        external_id: oauth ? form.external_id || null : null,
        account_id: oauth || (exchange && !ownLogin) ? Number(form.account_id) : null,
        auth_user: ownLogin ? form.auth_user || null : null,
        auth_pass: ownLogin ? form.auth_pass || null : null,
      });
      if (created.source !== 'local') {
        const r = await api.post<SyncResult>(`/task-lists/${created.id}/sync`).catch((e: Error) => {
          notifications.show({ color: 'red', message: e.message });
          return null;
        });
        if (r) notifications.show({ message: r.message });
      }
      qc.invalidateQueries({ queryKey: ['task-lists', kind] });
      onCreated(created);
      onClose();
    } catch (e) {
      notifications.show({ color: 'red', message: (e as Error).message });
    } finally {
      setAdding(false);
    }
  };

  return (
    <Sheet opened={opened} onClose={onClose} title={kind === 'tasks' ? 'Add task list' : 'Add memo list'}>
      <Stack>
        <Select
          label="Where it lives"
          data={sources}
          value={form.source}
          allowDeselect={false}
          onChange={(v) =>
            setForm((f) => ({
              ...f,
              source: v || 'local',
              external_id: '',
              account_id:
                v === 'exchange'
                  ? passwordAccounts[0]
                    ? String(passwordAccounts[0].id)
                    : 'manual'
                  : v === 'google' || v === 'microsoft'
                    ? String(accounts.find((a) => a.auth_type === v)?.id ?? '')
                    : '',
            }))
          }
        />
        <TextInput
          label="Name"
          placeholder={form.source === 'local' ? (kind === 'tasks' ? 'Groceries' : 'Ideas') : 'Uses the remote name if empty'}
          value={form.name}
          onChange={(e) => setForm((f) => ({ ...f, name: e.currentTarget.value }))}
        />
        {form.source === 'caldav' && (
          <>
            <TextInput
              label="CalDAV URL"
              description={
                kind === 'tasks'
                  ? 'A calendar collection that holds tasks (VTODO)'
                  : 'A calendar collection that holds journal entries (VJOURNAL)'
              }
              autoCapitalize="none"
              value={form.external_url}
              onChange={(e) => setForm((f) => ({ ...f, external_url: e.currentTarget.value }))}
            />
            <TextInput label="Username" autoCapitalize="none" value={form.auth_user} onChange={(e) => setForm((f) => ({ ...f, auth_user: e.currentTarget.value }))} />
            <PasswordInput label="Password" value={form.auth_pass} onChange={(e) => setForm((f) => ({ ...f, auth_pass: e.currentTarget.value }))} />
          </>
        )}
        {oauth && (
          <>
            <Select
              label={form.source === 'google' ? 'Google mailbox' : 'Microsoft mailbox'}
              description="Reconnect it under Settings → Accounts if access is refused (tasks need new consent)"
              placeholder={oauthAccounts.length ? 'Choose mailbox' : `Link a ${form.source === 'google' ? 'Google' : 'Microsoft'} mailbox first`}
              data={oauthAccounts.map((a) => ({ value: String(a.id), label: a.email }))}
              value={form.account_id || null}
              onChange={(v) => setForm((f) => ({ ...f, account_id: v || '', external_id: '' }))}
              allowDeselect={false}
            />
            {form.account_id && (
              <Select
                label="List"
                placeholder={remote.isLoading ? 'Loading…' : 'Default list'}
                data={(remote.data ?? []).map((l) => ({ value: l.id, label: l.default ? `${l.name} (default)` : l.name }))}
                value={form.external_id || null}
                onChange={(v) => setForm((f) => ({ ...f, external_id: v || '' }))}
                error={remote.error ? (remote.error as Error).message : undefined}
                clearable
              />
            )}
          </>
        )}
        {form.source === 'exchange' && (
          <>
            <Select
              label="Exchange mailbox"
              description="Uses the mailbox's Exchange login. Microsoft 365 / Outlook.com: use Microsoft To Do instead."
              data={[...passwordAccounts.map((a) => ({ value: String(a.id), label: a.email })), { value: 'manual', label: 'Enter a login instead' }]}
              value={form.account_id}
              onChange={(v) => setForm((f) => ({ ...f, account_id: v || 'manual' }))}
              allowDeselect={false}
            />
            {form.account_id === 'manual' && (
              <>
                <TextInput
                  label="Username"
                  placeholder="you@company.com or DOMAIN\user"
                  autoCapitalize="none"
                  value={form.auth_user}
                  onChange={(e) => setForm((f) => ({ ...f, auth_user: e.currentTarget.value }))}
                />
                <PasswordInput label="Password" value={form.auth_pass} onChange={(e) => setForm((f) => ({ ...f, auth_pass: e.currentTarget.value }))} />
              </>
            )}
            <TextInput
              label="EWS URL (optional)"
              placeholder="Found automatically"
              description="e.g. https://mail.company.com/EWS/Exchange.asmx"
              autoCapitalize="none"
              value={form.external_url}
              onChange={(e) => setForm((f) => ({ ...f, external_url: e.currentTarget.value }))}
            />
          </>
        )}
        <Button size="lg" fullWidth loading={adding} onClick={submit}>
          Add
        </Button>
      </Stack>
    </Sheet>
  );
}

