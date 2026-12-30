import { useState } from 'react';
import { Button, Group, Menu, Select, Stack, Text, TextInput } from '@mantine/core';
import { modals } from '@mantine/modals';
import { notifications } from '@mantine/notifications';
import { useQueryClient } from '@tanstack/react-query';
import { IconFolderPlus, IconMailOpened, IconPencil, IconTrash, IconTrashX } from '@tabler/icons-react';
import { useNavigate, useParams } from 'react-router';
import { api, type Account, type Folder } from '../lib/api';
import { encodeFolder } from '../lib/format';
import { folderTree, parentPath } from '../lib/folderTree';
import { keys, useFolders } from '../hooks/data';
import { folderLabel } from './Shell';

const TOP = '\u0000top';
const parentOf = (f: Folder, all: Folder[]) => parentPath(f, new Set(all.map((x) => x.path)));

function inside(f: Folder, ancestor: string, all: Folder[]): boolean {
  let p = parentOf(f, all);
  for (let i = 0; p && i < 64; i++) {
    if (p === ancestor) return true;
    const next = all.find((x) => x.path === p);
    p = next ? parentOf(next, all) : null;
  }
  return false;
}

export const isOrdinary = (f: Folder) => !f.special && f.path !== 'Snoozed';
export const canEmpty = (f: Folder | undefined) => f?.special === 'trash' || f?.special === 'junk';

function FolderForm({ folders, folder, parent, submit }: { folders: Folder[]; folder?: Folder; parent: string | null; submit: (name: string, parent: string | null) => Promise<void> }) {
  const [name, setName] = useState(folder?.name ?? '');
  const [place, setPlace] = useState(parent ?? TOP);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const places = folderTree(
    folders.filter((f) => f.path === parent || (f.selectable && f.path !== 'Snoozed' && (!folder || (f.path !== folder.path && !inside(f, folder.path, folders))))),
    new Set(),
    folderLabel,
  ).map(({ folder: f, depth }) => ({ value: f.path, label: `${'\u2003'.repeat(depth)}${folderLabel(f)}` }));
  return (
    <form
      onSubmit={async (e) => {
        e.preventDefault();
        setBusy(true);
        setError(null);
        try {
          await submit(name.trim(), place === TOP ? null : place);
          modals.closeAll();
        } catch (err) {
          setError((err as Error).message);
          setBusy(false);
        }
      }}
    >
      <Stack gap={14}>
        <TextInput data-autofocus label="Name" value={name} onChange={(e) => setName(e.currentTarget.value)} maxLength={200} error={error} />
        <Select label="Inside" data={[{ value: TOP, label: 'Top level' }, ...places]} value={place} onChange={(v) => setPlace(v ?? TOP)} allowDeselect={false} searchable maxDropdownHeight={260} />
        <Group justify="flex-end" gap={8}>
          <Button variant="default" onClick={() => modals.closeAll()}>
            Cancel
          </Button>
          <Button type="submit" loading={busy} disabled={!name.trim()}>
            {folder ? 'Save' : 'Create'}
          </Button>
        </Group>
      </Stack>
    </form>
  );
}

function confirm(title: string, text: string, label: string, danger: boolean, go: () => void) {
  modals.openConfirmModal({
    title,
    centered: true,
    children: (
      <Text fz={14} c="dimmed">
        {text}
      </Text>
    ),
    labels: { confirm: label, cancel: 'Cancel' },
    confirmProps: danger ? { color: 'red' } : undefined,
    onConfirm: go,
  });
}

/** Marks the inbox of several accounts as read ("All inboxes"). */
export function useMarkInboxesRead() {
  const qc = useQueryClient();
  return (accounts: Account[]) =>
    confirm('Mark all as read?', 'Every unread message in your inboxes is marked as read.', 'Mark all as read', false, async () => {
      const results = await Promise.allSettled(accounts.filter((a) => a.can_write !== false).map((a) => api.post(`/accounts/${a.id}/folders/read`, { path: 'INBOX' })));
      const failed = results.find((r) => r.status === 'rejected');
      if (failed) notifications.show({ color: 'red', title: 'Some inboxes could not be marked as read', message: (failed.reason as Error).message });
      void qc.invalidateQueries({ queryKey: ['messages'] });
      void qc.invalidateQueries({ queryKey: ['folders'] });
    });
}

/** Marks one tab of the inbox as read, in one account or in all of them. */
export function useMarkTabRead() {
  const qc = useQueryClient();
  return (accountId: number | undefined, category: string, label: string) =>
    confirm('Mark all as read?', `Every unread message in ${label} is marked as read.`, 'Mark all as read', false, async () => {
      try {
        await api.post('/inbox/read', { account_id: accountId ?? null, category });
      } catch (e) {
        notifications.show({ color: 'red', title: 'Not everything could be marked as read', message: (e as Error).message });
      }
      void qc.invalidateQueries({ queryKey: ['messages'] });
      void qc.invalidateQueries({ queryKey: ['folders'] });
    });
}

export function useFolderActions(accountId: number) {
  const { data: folders = [] } = useFolders(accountId > 0 ? accountId : undefined);
  const qc = useQueryClient();
  const navigate = useNavigate();
  const params = useParams();
  const open = Number(params.accountId) === accountId && params.folder ? decodeURIComponent(params.folder) : undefined;
  const base = `/accounts/${accountId}/folders`;

  const refresh = () =>
    Promise.all([qc.invalidateQueries({ queryKey: keys.folders(accountId) }), qc.invalidateQueries({ queryKey: ['messages', accountId] })]);
  const goTo = (path: string) => navigate(`/mail/${accountId}/${encodeFolder(path)}`);

  const run = async (busy: string, done: string, work: () => Promise<unknown>) => {
    const id = notifications.show({ message: busy, loading: true, autoClose: false, withCloseButton: false });
    try {
      await work();
      notifications.update({ id, message: done, loading: false, autoClose: 2000, withCloseButton: true });
    } catch (e) {
      notifications.update({ id, color: 'red', title: 'That did not work', message: (e as Error).message, loading: false, autoClose: 8000, withCloseButton: true });
    }
    await refresh();
  };

  const form = (title: string, folder: Folder | undefined, parent: string | null, submit: (name: string, parent: string | null) => Promise<void>) =>
    modals.open({ title, centered: true, children: <FolderForm folders={folders} folder={folder} parent={parent} submit={submit} /> });

  return {
    create: (parent?: Folder) =>
      form('New folder', undefined, parent?.path ?? null, async (name, into) => {
        await api.post(base, { name, parent: into });
        await refresh();
      }),
    edit: (f: Folder) =>
      form('Rename or move folder', f, parentOf(f, folders), async (name, into) => {
        const r = await api.post<{ path: string }>(`${base}/update`, { path: f.path, name, parent: into });
        const child = open ? folders.find((x) => x.path === open) : undefined;
        await refresh();
        if (open === f.path) goTo(r.path);
        // subfolder paths change with it, except on Exchange, where they are fixed ids
        else if (open && child && inside(child, f.path, folders) && r.path !== f.path) goTo(open.startsWith(f.path) ? r.path + open.slice(f.path.length) : open);
      }),
    remove: (f: Folder) => {
      const below = folders.filter((x) => inside(x, f.path, folders));
      const trash = folders.find((x) => x.special === 'trash');
      const gone = !!trash && inside(f, trash.path, folders);
      const gmail = folders.some((x) => /^\[(Gmail|Google Mail)\]/.test(x.path));
      const what = below.length ? `“${folderLabel(f)}” and its ${below.length} subfolder${below.length === 1 ? '' : 's'}` : `“${folderLabel(f)}”`;
      const mail = gmail ? 'The mail inside stays in All Mail.' : gone ? 'The mail inside is permanently deleted. This cannot be undone.' : 'The mail inside moves to Trash.';
      confirm('Delete folder?', `Delete ${what}? ${mail}`, gone ? 'Delete forever' : 'Delete', true, () => {
        if (open && (open === f.path || below.some((x) => x.path === open))) goTo('INBOX');
        void run('Deleting folder…', 'Folder deleted', () => api.del(`${base}?path=${encodeURIComponent(f.path)}`));
      });
    },
    empty: (f: Folder) => {
      const n = f.total ?? 0;
      const all = n ? `${n === 1 ? 'the 1 message' : `all ${n.toLocaleString()} messages`}` : 'everything';
      const below = folders.some((x) => inside(x, f.path, folders)) ? ' Folders inside it are deleted too.' : '';
      confirm(`Empty ${folderLabel(f)}?`, `Permanently delete ${all} in ${folderLabel(f)}?${below} This cannot be undone.`, `Empty ${folderLabel(f)}`, true, () => {
        void run(`Emptying ${folderLabel(f)}…`, `${folderLabel(f)} is empty`, () => api.post(`${base}/empty`, { path: f.path }));
      });
    },
    markRead: (f: Folder) =>
      confirm('Mark all as read?', `${f.unread ? `${f.unread.toLocaleString()} unread message${f.unread === 1 ? '' : 's'}` : 'Every message'} in ${folderLabel(f)} will be marked as read.`, 'Mark all as read', false, () => {
        void run('Marking as read…', 'All marked as read', () => api.post(`${base}/read`, { path: f.path }));
      }),
  };
}

/** What can be done with a folder, for the right-click menu and the phone's "…" menu. */
export function FolderMenuItems({ account, folder, onPick }: { account: Account; folder: Folder; onPick?: () => void }) {
  const act = useFolderActions(account.id);
  if (account.can_write === false) return null;
  const pick = (go: () => void) => () => {
    onPick?.();
    go();
  };
  return (
    <>
      <Menu.Item disabled={!folder.unread} leftSection={<IconMailOpened size={16} stroke={1.75} />} onClick={pick(() => act.markRead(folder))}>
        Mark all as read
      </Menu.Item>
      <Menu.Item leftSection={<IconFolderPlus size={16} stroke={1.75} />} onClick={pick(() => act.create(folder))}>
        New subfolder…
      </Menu.Item>
      {isOrdinary(folder) && (
        <>
          <Menu.Item leftSection={<IconPencil size={16} stroke={1.75} />} onClick={pick(() => act.edit(folder))}>
            Rename or move…
          </Menu.Item>
          <Menu.Item color="red" leftSection={<IconTrash size={16} stroke={1.75} />} onClick={pick(() => act.remove(folder))}>
            Delete folder…
          </Menu.Item>
        </>
      )}
      {canEmpty(folder) && (
        <Menu.Item color="red" leftSection={<IconTrashX size={16} stroke={1.75} />} onClick={pick(() => act.empty(folder))}>
          Empty {folderLabel(folder)}…
        </Menu.Item>
      )}
    </>
  );
}
