import { useEffect, useRef, useState, type ReactNode } from 'react';
import {
  Box,
  Button,
  Checkbox,
  ColorInput,
  Group,
  PasswordInput,
  Select,
  Stack,
  Switch,
  Text,
  Textarea,
  TextInput,
  Title,
  useComputedColorScheme,
} from '@mantine/core';
import { modals } from '@mantine/modals';
import { notifications } from '@mantine/notifications';
import { useQuery, useQueryClient } from '@tanstack/react-query';
import {
  IconActivity,
  IconMail,
  IconPhoto,
  IconShieldLock,
  IconTrash,
  IconUserPlus,
  IconUsers,
  IconPalette,
  IconServer,
  IconSend,
  IconArrowLeft,
  IconKey,
  IconDeviceMobile,
} from '@tabler/icons-react';
import { Navigate, useNavigate, useParams } from 'react-router';
import {
  api,
  type AdminInvite,
  type AdminOverview,
  type AdminSettings,
  type AdminSyncRow,
  type AdminUser,
  type AdminUserDetail,
  type BrandAssets,
} from '../lib/api';
import { applyBrand, brandFromStatus, useAppName, useBrand } from '../lib/brand';
import { keys, useMe, useStatus } from '../hooks/data';
import { OfflineBanner, useIsDesktop } from '../components/Shell';
import { UpdatesSection } from '../components/Updates';
import { AuditLogs } from '../components/AuditLogs';
import { RolesPanel, SsoPanel, UserRoleSelect, useRoles } from '../components/Enterprise';
import { Logo } from '../components/Logo';
import { Circle, Group as RowGroup, ListRow, PersonAvatar, Sheet } from '../components/ui';

type Section = 'people' | 'invites' | 'server' | 'branding' | 'access' | 'audit' | 'roles' | 'sso';
const SECTION_PERMISSION: Record<Section, string> = { people: 'people.read', invites: 'invites.read', server: 'server.read', branding: 'branding.manage', access: 'access.manage', audit: 'audit.read', roles: 'roles.manage', sso: 'sso.manage' };

const SECTIONS: { id: Section; label: string; icon: typeof IconUsers }[] = [
  { id: 'people', label: 'People', icon: IconUsers },
  { id: 'invites', label: 'Invites', icon: IconMail },
  { id: 'server', label: 'Server', icon: IconServer },
  { id: 'branding', label: 'Branding', icon: IconPalette },
  { id: 'access', label: 'Access', icon: IconShieldLock },
  { id: 'audit', label: 'Audit logs', icon: IconActivity },
  { id: 'roles', label: 'Roles & permissions', icon: IconShieldLock },
  { id: 'sso', label: 'Single sign-on', icon: IconKey },
];

function downloadCsv(filename: string, headers: string[], rows: (string | number | boolean)[][]) {
  const cell = (value: string | number | boolean) => {
    let text = String(value);
    if (/^[\s]*[=+@-]/.test(text)) text = `'${text}`;
    return `"${text.replaceAll('"', '""')}"`;
  };
  const url = URL.createObjectURL(new Blob(['\uFEFF', [headers, ...rows].map((row) => row.map(cell).join(',')).join('\r\n')], { type: 'text/csv;charset=utf-8' }));
  const link = document.createElement('a');
  link.href = url;
  link.download = filename;
  document.body.append(link);
  link.click();
  link.remove();
  setTimeout(() => URL.revokeObjectURL(url), 1000);
}

function useAdminQueries(can: (permission: string) => boolean) {
  const users = useQuery({
    queryKey: ['admin-users'],
    queryFn: () => api.get<AdminUser[]>('/admin/users'),
    enabled: can('people.read'),
  });
  const invites = useQuery({
    queryKey: ['admin-invites'],
    queryFn: () => api.get<AdminInvite[]>('/admin/invites'),
    enabled: can('invites.read'),
  });
  const overview = useQuery({
    queryKey: ['admin-overview'],
    queryFn: () => api.get<AdminOverview>('/admin/overview'),
    enabled: can('people.read'),
  });
  const settings = useQuery({
    queryKey: ['admin-settings'],
    queryFn: () => api.get<AdminSettings>('/admin/settings'),
    enabled: can('access.manage') || can('branding.manage'),
  });
  const sync = useQuery({
    queryKey: ['admin-sync'],
    queryFn: () => api.get<{ accounts: AdminSyncRow[] }>('/admin/sync'),
    enabled: can('server.read'),
    refetchInterval: 8_000,
  });
  return { users, invites, overview, settings, sync };
}

export function AdminPage() {
  const navigate = useNavigate();
  const { section: sectionParam, id: idParam } = useParams();
  const section = (SECTIONS.some((s) => s.id === sectionParam) ? sectionParam : 'people') as Section;
  const selectedId = idParam ? Number(idParam) : null;
  const detailOpen = section === 'roles' ? !!idParam : !!selectedId;
  const { data: me, isLoading: meLoading } = useMe();
  const desktop = useIsDesktop();
  const can = (permission: string) => !!me?.is_admin || !!me?.permissions?.includes(permission);
  const allowedSections = SECTIONS.filter((s) => can(SECTION_PERMISSION[s.id]));
  const q = useAdminQueries(can);
  const [inviteOpen, setInviteOpen] = useState(false);
  const [createOpen, setCreateOpen] = useState(false);

  useEffect(() => {
    if (!sectionParam || !SECTIONS.some((s) => s.id === sectionParam)) {
      navigate('/admin/people', { replace: true });
    }
  }, [sectionParam, navigate]);

  if (meLoading) return null;
  if (!me || !allowedSections.length) return <Navigate to="/" replace />;
  if (!can(SECTION_PERMISSION[section])) return <Navigate to={`/admin/${allowedSections[0].id}`} replace />;

  const go = (s: Section, id?: number | null) => {
    if (id) navigate(`/admin/${s}/${id}`);
    else navigate(`/admin/${s}`);
  };

  const list = section === 'roles' ? <RolesPanel pane="list" /> : (
    <AdminList
      section={section}
      selectedId={selectedId}
      users={q.users.data ?? []}
      invites={q.invites.data ?? []}
      overview={q.overview.data}
      onSelect={(id) => go(section, id)}
      onInvite={() => setInviteOpen(true)}
      onCreate={() => setCreateOpen(true)}
    />
  );

  const detail = (
    <AdminDetail
      section={section}
      selectedId={selectedId}
      meId={me.id}
      invites={q.invites.data ?? []}
      settings={q.settings.data}
      sync={q.sync.data?.accounts ?? []}
      overview={q.overview.data}
      onRefresh={() => {
        if (can('people.read')) { q.users.refetch(); q.overview.refetch(); }
        if (can('invites.read')) q.invites.refetch();
        if (can('access.manage') || can('branding.manage')) q.settings.refetch();
        if (can('server.read')) q.sync.refetch();
      }}
      onBack={() => go(section)}
      onInvite={() => setInviteOpen(true)}
    />
  );

  return (
    <div className="pm-mail-shell pm-admin-root">
      <nav className="pm-sidebar pm-admin-sidebar" aria-label="Admin">
        <div className="pm-sidebar-brand">
          <Logo size={22} />
        </div>
        <Text fw={700} fz={11} c="dimmed" tt="uppercase" style={{ letterSpacing: '0.06em' }} px={14} pt={6} pb={4}>
          Admin
        </Text>
        <div className="pm-sidebar-scroll">
          {allowedSections.map((s) => {
            const Icon = s.icon;
            const count =
              s.id === 'people'
                ? q.overview.data?.users
                : s.id === 'invites'
                  ? q.overview.data?.pending_invites
                  : undefined;
            return (
              <button
                key={s.id}
                type="button"
                className="pm-navitem"
                data-active={section === s.id}
                onClick={() => go(s.id)}
              >
                <Icon size={17} stroke={1.6} />
                <span style={{ flex: 1, textAlign: 'left', overflow: 'hidden', textOverflow: 'ellipsis' }}>{s.label}</span>
                {count != null ? <span className="pm-count">{count}</span> : null}
              </button>
            );
          })}
        </div>
        <div className="pm-admin-sidebar-foot">
          <button type="button" className="pm-navitem" onClick={() => navigate('/')}>
            <IconArrowLeft size={17} stroke={1.6} />
            <span>Back to mail</span>
          </button>
        </div>
      </nav>

      <div className="pm-mail-main">
        <OfflineBanner context="admin" />
        <div className="pm-admin-shell">
          {section !== 'people' && section !== 'invites' && section !== 'roles' ? (
            <div className="pm-admin-settings" data-section={section}>{detail}</div>
          ) : desktop ? (
            <div
              className="pm-mail-split"
              data-reader={detailOpen ? 'open' : 'closed'}
            >
              <section className="pm-mail-pane pm-mail-pane-list">{list}</section>
              <section className="pm-mail-pane pm-mail-pane-reader">{detail}</section>
            </div>
          ) : detailOpen ? (
            <div className="pm-admin-mobile">{detail}</div>
          ) : (
            <div className="pm-admin-mobile">{list}</div>
          )}
        </div>
      </div>

      <InviteSheet
        opened={inviteOpen}
        onClose={() => setInviteOpen(false)}
        onCreated={() => {
          q.invites.refetch();
          q.overview.refetch();
        }}
      />
      <CreateUserSheet opened={createOpen} onClose={() => setCreateOpen(false)} onDone={() => { setCreateOpen(false); q.users.refetch(); q.overview.refetch(); }} />
    </div>
  );
}

function AdminList({
  section,
  selectedId,
  users,
  invites,
  overview,
  onSelect,
  onInvite,
  onCreate,
}: {
  section: Section;
  selectedId: number | null;
  users: AdminUser[];
  invites: AdminInvite[];
  overview?: AdminOverview;
  onSelect: (id: number) => void;
  onInvite: () => void;
  onCreate: () => void;
}) {
  const [q, setQ] = useState('');
  const [filter, setFilter] = useState('all');
  const [sort, setSort] = useState('newest');
  const [selected, setSelected] = useState<number[]>([]);
  const [bulkBusy, setBulkBusy] = useState(false);
  const qc = useQueryClient();
  const { data: actor } = useMe();
  const canManagePeople = !!actor?.is_admin || !!actor?.permissions?.includes('people.manage');
  useEffect(() => { setQ(''); setFilter('all'); setSelected([]); }, [section]);
  useEffect(() => { setSelected((ids) => ids.filter((id) => users.some((u) => u.id === id))); }, [users]);
  const bulk = async (action: 'verify' | 'remind') => {
    const targets = users.filter((u) => selected.includes(u.id) && (action === 'verify' ? !u.email_verified : u.accounts === 0));
    setBulkBusy(true);
    const results = await Promise.allSettled(targets.map((u) => action === 'verify' ? api.patch(`/admin/users/${u.id}`, { mark_verified: true }) : api.post(`/admin/users/${u.id}/remind`)));
    const failed = results.filter((r) => r.status === 'rejected');
    notifications.show({ color: failed.length ? 'orange' : 'teal', message: `${results.length - failed.length} succeeded, ${failed.length} failed.${failed.length ? ` ${(failed[0] as PromiseRejectedResult).reason?.message || 'Try again.'}` : ''}` });
    await Promise.all([qc.invalidateQueries({ queryKey: ['admin-users'] }), qc.invalidateQueries({ queryKey: ['admin-overview'] }), qc.invalidateQueries({ queryKey: ['admin-user'] })]);
    setSelected(targets.filter((_, i) => results[i].status === 'rejected').map((u) => u.id));
    setBulkBusy(false);
  };
  const needle = q.trim().toLowerCase();

  if (section === 'people') {
    const rows = users.filter((u) => (!needle || `${u.name} ${u.email}`.toLowerCase().includes(needle)) &&
      (filter === 'all' || (filter === 'admins' && u.is_admin) || (filter === 'waiting' && u.accounts === 0) || (filter === 'unverified' && !u.email_verified)))
      .sort((a, b) => sort === 'name' ? a.name.localeCompare(b.name) : Date.parse(b.created_at) - Date.parse(a.created_at));
    return (
      <PaneList
        title="People"
        subtitle={`${users.length} people${overview ? ` · ${overview.admins} admins · ${overview.waiting_for_mailbox} without a mailbox` : ''}`}
        search={q}
        onSearch={setQ}
        actions={
          <>
            <Circle label="Invite" primary disabled={!actor?.is_admin && !actor?.permissions?.includes('invites.manage')} onClick={onInvite}>
              <IconSend size={18} />
            </Circle>
            <Circle label="Create with password" disabled={!canManagePeople} onClick={onCreate}>
              <IconUserPlus size={18} />
            </Circle>
          </>
        }
      >
        <div className="pm-admin-list-tools">
          <Select aria-label="Filter people" size="xs" value={filter} onChange={(v) => setFilter(v || 'all')} allowDeselect={false} data={[{ value: 'all', label: `All people (${users.length})` }, { value: 'admins', label: 'Admins' }, { value: 'waiting', label: 'No mailbox' }, { value: 'unverified', label: 'Unverified' }]} />
          <Select aria-label="Sort people" size="xs" value={sort} onChange={(v) => setSort(v || 'newest')} allowDeselect={false} data={[{ value: 'newest', label: 'Newest first' }, { value: 'name', label: 'Name A–Z' }]} />
        </div>
        <div className="pm-admin-bulkbar">
          <Checkbox size="xs" aria-label="Select all visible people" disabled={bulkBusy || !rows.length} checked={rows.length > 0 && rows.every((u) => selected.includes(u.id))} indeterminate={rows.some((u) => selected.includes(u.id)) && !rows.every((u) => selected.includes(u.id))} onChange={(e) => setSelected(e.currentTarget.checked ? [...new Set([...selected, ...rows.map((u) => u.id)])] : selected.filter((id) => !rows.some((u) => u.id === id)))} />
          <Text size="xs" c="dimmed">{selected.length ? `${selected.length} selected` : `${rows.length} results`}</Text>
          <Button size="compact-xs" variant="default" onClick={() => downloadCsv('people.csv', ['Name', 'Email', 'Role', 'Mailboxes', 'Verified', 'Joined'], rows.filter((u) => !selected.length || selected.includes(u.id)).map((u) => [u.name, u.email, u.is_admin ? 'Admin' : 'Member', u.accounts, u.email_verified, u.created_at]))}>Export CSV</Button>
          {!!selected.length && canManagePeople && <>
            <Button size="compact-xs" variant="default" disabled={bulkBusy || !users.some((u) => selected.includes(u.id) && !u.email_verified)} onClick={() => modals.openConfirmModal({ title: 'Verify selected email addresses?', children: <Text size="sm">Only verify addresses you have confirmed belong to these people.</Text>, labels: { confirm: 'Verify emails', cancel: 'Cancel' }, onConfirm: () => bulk('verify') })}>Verify emails</Button>
            <Button size="compact-xs" variant="default" loading={bulkBusy} disabled={!users.some((u) => selected.includes(u.id) && u.accounts === 0)} onClick={() => bulk('remind')}>Send reminders</Button>
            <Button size="compact-xs" variant="subtle" disabled={bulkBusy} onClick={() => setSelected([])}>Clear</Button>
          </>}
        </div>
        {rows.map((u) => (
          <div key={u.id} className="pm-admin-selectable-row" data-active={selectedId === u.id} data-selected={selected.includes(u.id)}>
          <Checkbox size="xs" aria-label={`Select ${u.name}`} disabled={bulkBusy} checked={selected.includes(u.id)} onChange={(e) => setSelected(e.currentTarget.checked ? [...selected, u.id] : selected.filter((id) => id !== u.id))} />
          <button type="button" className="pm-admin-row" data-active={selectedId === u.id} onClick={() => onSelect(u.id)}>
            <PersonAvatar person={u} />
            <span className="pm-admin-row-body">
              <span className="pm-admin-row-title">{u.name}</span>
              <span className="pm-admin-row-sub">{u.email}</span>
              <span className="pm-admin-row-meta">{u.accounts} mailbox{u.accounts === 1 ? '' : 'es'} · {u.email_verified ? 'Verified' : 'Unverified'}</span>
            </span>
            <StatusChip user={u} />
          </button>
          {!selectedId && actor?.is_admin && <div className="pm-admin-person-role"><UserRoleSelect user={u} onChanged={() => {}} /></div>}
          </div>
        ))}
        {rows.length === 0 && <Empty text="No people match" />}
      </PaneList>
    );
  }

  if (section === 'invites') {
    const pending = invites.filter((i) => !i.accepted_at && Date.parse(i.expires_at) > Date.now());
    const rows = invites.filter((i) => (!needle || `${i.name} ${i.email}`.toLowerCase().includes(needle)) &&
      (filter === 'all' || (filter === 'active' && !i.accepted_at && Date.parse(i.expires_at) > Date.now()) || (filter === 'expired' && !i.accepted_at && Date.parse(i.expires_at) <= Date.now()) || (filter === 'accepted' && !!i.accepted_at)))
      .sort((a, b) => Date.parse(b.created_at) - Date.parse(a.created_at));
    return (
      <PaneList
        title="Invites"
        subtitle={`${pending.length} pending`}
        search={q}
        onSearch={setQ}
        actions={
          <Circle label="Invite" primary onClick={onInvite}>
            <IconSend size={18} />
          </Circle>
        }
      >
        <div className="pm-admin-list-tools">
          <Select aria-label="Filter invitations" size="xs" value={filter} onChange={(v) => setFilter(v || 'all')} allowDeselect={false} data={[{ value: 'all', label: 'All invitations' }, { value: 'active', label: 'Active' }, { value: 'expired', label: 'Expired' }, { value: 'accepted', label: 'Accepted' }]} />
          <Text size="xs" c="dimmed">{rows.length} results</Text>
          <Button size="compact-xs" variant="default" onClick={() => downloadCsv('invitations.csv', ['Name', 'Email', 'Role', 'Status', 'Expires'], rows.map((i) => [i.name, i.email, i.is_admin ? 'Admin' : 'Member', i.accepted_at ? 'Accepted' : Date.parse(i.expires_at) <= Date.now() ? 'Expired' : 'Pending', i.expires_at]))}>Export CSV</Button>
        </div>
        {rows.map((i) => (
          <button key={i.id} type="button" className="pm-admin-row" data-active={selectedId === i.id} onClick={() => onSelect(i.id)}>
            <PersonAvatar person={{ name: i.name || i.email || 'Open invite', email: i.email }} />
            <span className="pm-admin-row-body">
              <span className="pm-admin-row-title">{i.name || i.email || 'Open invite link'}</span>
              <span className="pm-admin-row-sub">{i.email || 'Anyone with the link'}{i.is_admin ? ' · admin' : ''}</span>
            </span>
            <span className="pm-admin-chip">{i.accepted_at ? 'Accepted' : Date.parse(i.expires_at) <= Date.now() ? 'Expired' : 'Pending'}</span>
          </button>
        ))}
        {rows.length === 0 && <Empty text="No invitations match" />}
      </PaneList>
    );
  }

  return (
    <PaneList title={SECTIONS.find((s) => s.id === section)?.label ?? 'Admin'}>
      <Box px={16} py={20}>
        <Text fz={14} c="dimmed">
          {section === 'server' && 'Health and sync for every mailbox on this server.'}
          {section === 'branding' && 'Name, logos and accent for login and PWA.'}
          {section === 'access' && 'Registration, 2FA and which mailbox sends invites.'}
        </Text>
      </Box>
    </PaneList>
  );
}

function AdminDetail({
  section,
  selectedId,
  meId,
  invites,
  settings,
  sync,
  overview,
  onRefresh,
  onBack,
  onInvite,
}: {
  section: Section;
  selectedId: number | null;
  meId: number;
  invites: AdminInvite[];
  settings?: AdminSettings;
  sync: AdminSyncRow[];
  overview?: AdminOverview;
  onRefresh: () => void;
  onBack: () => void;
  onInvite: () => void;
}) {
  const desktop = useIsDesktop();

  if (section === 'people') {
    if (!selectedId) {
      return (
        <EmptyDetail
          title="Select a person"
          text="Invite someone by email, or open a person to manage their login, sessions and mailboxes."
          action={
            <Button leftSection={<IconSend size={16} />} onClick={onInvite}>
              Invite person
            </Button>
          }
        />
      );
    }
    return <PersonDetail id={selectedId} meId={meId} onBack={desktop ? undefined : onBack} onChanged={onRefresh} />;
  }

  if (section === 'invites') {
    if (!selectedId) {
      return (
        <EmptyDetail
          title="Select an invite"
          text="Pending invites show here. Resend or revoke from the detail pane."
          action={
            <Button leftSection={<IconSend size={16} />} onClick={onInvite}>
              Send invite
            </Button>
          }
        />
      );
    }
    const invite = invites.find((i) => i.id === selectedId);
    if (!invite) return <EmptyDetail title="Invite gone" text="It may have been revoked." />;
    return <InviteDetail invite={invite} onBack={desktop ? undefined : onBack} onChanged={onRefresh} />;
  }

  if (section === 'server') {
    return <ServerDetail overview={overview} sync={sync} />;
  }
  if (section === 'branding') {
    return <BrandingDetail settings={settings} onChanged={onRefresh} />;
  }
  if (section === 'audit') {
    return <DetailShell title="Audit logs" subtitle="Administrative requests, actors and outcomes."><AuditLogs /></DetailShell>;
  }
  if (section === 'roles') return <RolesPanel />;
  if (section === 'sso') return <DetailShell title="Single sign-on" subtitle="Identity providers and sign-in policy."><SsoPanel /></DetailShell>;
  return <AccessDetail settings={settings} onChanged={onRefresh} />;
}

function PersonDetail({ id, meId, onBack, onChanged }: { id: number; meId: number; onBack?: () => void; onChanged: () => void }) {
  const navigate = useNavigate();
  const appName = useAppName();
  const { data: actor } = useMe();
  const { data, refetch, isLoading } = useQuery({
    queryKey: ['admin-user', id],
    queryFn: () => api.get<AdminUserDetail>(`/admin/users/${id}`),
  });
  const [pw, setPw] = useState('');
  const [name, setName] = useState('');
  const [busy, setBusy] = useState(false);
  const privilegedTarget = !!data?.is_admin || (!!data?.admin_role && data.admin_role !== 'member');
  const canEdit = !!actor?.is_admin || (!!actor?.permissions?.includes('people.manage') && !privilegedTarget);
  const canSessions = !!actor?.is_admin || (!!actor?.permissions?.includes('sessions.manage') && !privilegedTarget);
  useEffect(() => { if (data) setName(data.name); }, [data?.id, data?.name]);

  if (isLoading || !data) {
    return (
      <DetailShell title="Person" onBack={onBack}>
        <Text c="dimmed" px={20}>
          Loading…
        </Text>
      </DetailShell>
    );
  }

  const patch = async (body: Record<string, unknown>, ok?: string) => {
    setBusy(true);
    try {
      const res = await api.patch<{ user: AdminUser; temp_password?: string }>(`/admin/users/${id}`, body);
      if (res.temp_password) notifications.show({ title: 'Password set', message: res.temp_password });
      else if (ok) notifications.show({ message: ok });
      refetch();
      onChanged();
    } catch (e) {
      notifications.show({ message: (e as Error).message });
    } finally {
      setBusy(false);
    }
  };

  return (
    <DetailShell
      title={data.name}
      avatar={<PersonAvatar person={data} size={44} />}
      subtitle={data.email}
      onBack={onBack}
      actions={
        id !== meId && canEdit ? (
          <Circle
            size={36}
            label="Delete"
            onClick={() =>
              modals.openConfirmModal({
                title: `Delete ${data.email}?`,
                children: <Text fz={14} c="dimmed">Their login and connected mailboxes leave this server. Mail stays at their provider.</Text>,
                labels: { confirm: 'Delete', cancel: 'Cancel' },
                confirmProps: { color: 'red' },
                onConfirm: async () => {
                  await api.del(`/admin/users/${id}`);
                  onChanged();
                  navigate('/admin/people');
                },
              })
            }
          >
            <IconTrash size={16} />
          </Circle>
        ) : undefined
      }
    >
      <Stack gap={20} px={20} pb={32} className="pm-admin-person-sections">
        <Group gap={8}>
          <StatusChip user={data} />
          {!data.email_verified && <span className="pm-admin-chip pm-admin-chip-warn">Unverified</span>}
        </Group>

        <RowGroup title="Profile">
          <Stack gap={12} p={14}>
            <TextInput label="Display name" readOnly={!canEdit} value={name} onChange={(e) => setName(e.currentTarget.value)} maxLength={128} />
            <TextInput label="Login email" value={data.email} readOnly description="The address used to sign in to this server." />
            <Group justify="space-between">
              <Text size="xs" c="dimmed">Joined {new Date(data.created_at).toLocaleDateString()}</Text>
              <Button size="xs" loading={busy} disabled={!canEdit || !name.trim() || name.trim() === data.name} onClick={() => patch({ name: name.trim() }, 'Profile saved')}>Save changes</Button>
            </Group>
          </Stack>
        </RowGroup>

        <div className="pm-admin-account-summary">
          <Stat label="Mailboxes" value={data.accounts_list.length} />
          <Stat label="Sessions" value={data.sessions.length} />
          <Stat label="Passkeys" value={data.passkeys} />
        </div>

        <RowGroup title="Mailboxes">
          {data.accounts_list.length === 0 ? (
            <Box px={16} py={14}>
              <Text fz={14} c="dimmed">
                Waiting to connect an email on {appName}.
              </Text>
              <Button mt={12} size="sm" variant="default" disabled={!canEdit} loading={busy} onClick={() => api.post(`/admin/users/${id}/remind`).then(() => notifications.show({ message: 'Reminder sent' })).catch((e) => notifications.show({ message: (e as Error).message }))}>
                Email a reminder
              </Button>
            </Box>
          ) : (
            data.accounts_list.map((a) => (
              <ListRow key={a.id} icon={<IconMail size={16} />} title={a.name} subtitle={a.email} chevron={false} />
            ))
          )}
        </RowGroup>

        <RowGroup title="Role">
          <ListRow
            title="Administrative role"
            subtitle="Permissions apply immediately to existing sessions"
            chevron={false}
            right={
              <UserRoleSelect user={data} onChanged={() => { refetch(); onChanged(); }} />
            }
          />
          {!data.email_verified && canEdit && (
            <ListRow
              title="Mark email verified"
              subtitle="Trust this login without a verification link"
              chevron={false}
              right={
                <Button size="xs" variant="default" loading={busy} onClick={() => patch({ mark_verified: true }, 'Verified')}>
                  Verify
                </Button>
              }
            />
          )}
        </RowGroup>

        {canEdit && <RowGroup title="Password">
          <Box px={16} py={14}>
            <PasswordInput label="Temporary password" value={pw} onChange={(e) => setPw(e.currentTarget.value)} mb={10} />
            <Button
              size="sm"
              disabled={pw.length < 8 || busy}
              onClick={() => {
                patch({ reset_password: pw });
                setPw('');
              }}
            >
              Set password
            </Button>
          </Box>
        </RowGroup>}

        <RowGroup
          title="Sessions"
          footer={`${data.passkeys} passkey${data.passkeys === 1 ? '' : 's'}`}
        >
          {data.sessions.map((s) => (
            <ListRow
              key={s.id}
              icon={<IconKey size={16} />}
              title={s.device}
              subtitle={`${s.ip || 'unknown IP'} · ${new Date(s.last_seen_at || s.created_at).toLocaleString()}`}
              chevron={false}
              right={
                <Circle
                  size={32}
                  label="Revoke"
                  disabled={!canSessions}
                  onClick={async () => {
                    await api.del(`/admin/users/${id}/sessions/${s.id}`);
                    refetch();
                  }}
                >
                  <IconTrash size={14} />
                </Circle>
              }
            />
          ))}
          {data.sessions.length === 0 && (
            <Box px={16} py={12}>
              <Text fz={13} c="dimmed">
                No active sessions
              </Text>
            </Box>
          )}
          {data.sessions.length > 0 && canSessions && (
            <Box px={16} py={12}>
              <Button
                size="xs"
                variant="default"
                loading={busy}
                onClick={() => modals.openConfirmModal({
                  title: `Sign ${data.name} out of all devices?`,
                  children: <Text size="sm">Every active session will end. They will need to sign in again.</Text>,
                  labels: { confirm: 'Revoke all sessions', cancel: 'Cancel' },
                  confirmProps: { color: 'red' },
                  onConfirm: async () => {
                    setBusy(true);
                    try {
                      await api.post(`/admin/users/${id}/revoke-sessions`);
                      notifications.show({ message: 'All sessions revoked' });
                      await refetch();
                    } catch (e) {
                      notifications.show({ color: 'red', message: (e as Error).message });
                    } finally { setBusy(false); }
                  },
                })}
              >
                Revoke all sessions
              </Button>
            </Box>
          )}
        </RowGroup>

        <RowGroup title="Push devices">
          {data.push_devices.map((p) => (
            <ListRow
              key={p.id}
              icon={<IconDeviceMobile size={16} />}
              title={p.device_name || 'Device'}
              subtitle={new Date(p.created_at).toLocaleString()}
              chevron={false}
              right={
                <Circle
                  size={32}
                  label="Remove"
                  disabled={!canSessions}
                  onClick={async () => {
                    await api.del(`/admin/users/${id}/push/${p.id}`);
                    refetch();
                  }}
                >
                  <IconTrash size={14} />
                </Circle>
              }
            />
          ))}
          {data.push_devices.length === 0 && (
            <Box px={16} py={12}>
              <Text fz={13} c="dimmed">
                No push devices
              </Text>
            </Box>
          )}
        </RowGroup>
      </Stack>
    </DetailShell>
  );
}

type InviteCreated = { invite: AdminInvite; token: string; url: string; mail_error?: string | null };

async function copyText(text: string) {
  try {
    await navigator.clipboard.writeText(text);
    notifications.show({ message: 'Link copied' });
  } catch {
    notifications.show({ message: text });
  }
}

function InviteDetail({ invite, onBack, onChanged }: { invite: AdminInvite; onBack?: () => void; onChanged: () => void }) {
  const navigate = useNavigate();
  const [busy, setBusy] = useState(false);
  const [link, setLink] = useState<string | null>(null);
  const open = !invite.email;
  const title = invite.name || invite.email || 'Open invite link';

  const regenerate = async (send: boolean) => {
    setBusy(true);
    try {
      const res = await api.post<InviteCreated>(`/admin/invites/${invite.id}/resend`);
      setLink(res.url);
      await copyText(res.url);
      if (send && invite.email) {
        if (res.mail_error) notifications.show({ title: 'Link ready, email failed', message: res.mail_error });
        else notifications.show({ message: 'Invite email sent' });
      }
      onChanged();
    } catch (e) {
      notifications.show({ message: (e as Error).message });
    } finally {
      setBusy(false);
    }
  };

  return (
    <DetailShell title={title} avatar={<PersonAvatar person={{ name: title, email: invite.email }} size={44} />} subtitle={open ? 'Anyone with the link · picks their own login email' : invite.email} onBack={onBack}>
      <Stack gap={16} px={20} pb={32}>
        <Text fz={14} c="dimmed">
          Expires {new Date(invite.expires_at).toLocaleString()}
          {invite.last_sent_at ? ` · touched ${new Date(invite.last_sent_at).toLocaleString()}` : ''}
          {invite.is_admin ? ' · will be admin' : ''}
        </Text>
        {link && (
          <TextInput label="Invite link" value={link} readOnly rightSectionWidth={70} rightSection={<Button size="compact-xs" variant="subtle" onClick={() => copyText(link)}>Copy</Button>} />
        )}
        <Group>
          {!invite.accepted_at && <>
          <Button loading={busy} variant="default" onClick={() => regenerate(false)}>
            New link + copy
          </Button>
          {!open && (
            <Button loading={busy} leftSection={<IconSend size={16} />} onClick={() => regenerate(true)}>
              Email again
            </Button>
          )}
          </>}
          <Button
            variant="default"
            color="red"
            loading={busy}
            onClick={async () => {
              setBusy(true);
              try {
                await api.del(`/admin/invites/${invite.id}`);
                onChanged();
                navigate('/admin/invites');
              } catch (e) {
                notifications.show({ message: (e as Error).message });
              } finally {
                setBusy(false);
              }
            }}
          >
            Revoke
          </Button>
        </Group>
        <Text fz={13} c="dimmed">
          Regenerating invalidates the previous link.
        </Text>
      </Stack>
    </DetailShell>
  );
}

function ServerDetail({ overview, sync }: { overview?: AdminOverview; sync: AdminSyncRow[] }) {
  return (
    <DetailShell title="Server" subtitle="Health, updates and mailbox sync.">
      <Stack gap={20} px={20} pb={32}>
        <div className="pm-admin-stats">
          <Stat label="People" value={overview?.users ?? '…'} />
          <Stat label="Mailboxes" value={overview?.accounts ?? '…'} />
          <Stat label="IDLE live" value={overview?.idle_running ?? '…'} />
          <Stat label="Pending invites" value={overview?.pending_invites ?? '…'} />
        </div>
        <UpdatesSection />
        <RowGroup title="Sync" footer="Index progress across every connected mailbox.">
          {sync.map((a) => (
            <ListRow
              key={a.account_id}
              icon={<IconActivity size={16} />}
              title={a.name}
              subtitle={`${a.email} · ${a.idle ? 'watching' : 'idle off'}${a.folder ? ` · ${a.folder}` : ''}`}
              chevron={false}
              right={
                <Text fz={12} c="dimmed">
                  {a.total ? `${a.done}/${a.total}` : '-'}
                </Text>
              }
            />
          ))}
          {sync.length === 0 && (
            <Box px={16} py={14}>
              <Text fz={14} c="dimmed">
                No mailboxes yet.
              </Text>
            </Box>
          )}
        </RowGroup>
      </Stack>
    </DetailShell>
  );
}
function BrandingDetail({ settings, onChanged }: { settings?: AdminSettings; onChanged: () => void }) {
  const qc = useQueryClient();
  const brand = useBrand();
  const { refetch: refetchStatus } = useStatus();
  const [saving, setSaving] = useState(false);
  const [form, setForm] = useState({
    app_name: '',
    short_name: '',
    description: '',
    accent: '#0a84ff',
  });

  useEffect(() => {
    if (!settings) return;
    setForm({
      app_name: settings.app_name,
      short_name: settings.short_name,
      description: settings.description,
      accent: settings.accent,
    });
  }, [settings]);

  const save = async () => {
    setSaving(true);
    try {
      await api.put('/admin/settings', {
        allow_registration: !!settings?.allow_registration,
        invite_only: !!settings?.invite_only,
        require_2fa: !!settings?.require_2fa,
        system_mail_account_id: settings?.system_mail_account_id ?? null,
        ...form,
      });
      const status = await refetchStatus();
      if (status.data) {
        applyBrand(brandFromStatus(status.data));
        qc.setQueryData(keys.status, status.data);
      }
      onChanged();
      notifications.show({ message: 'Branding saved' });
    } catch (e) {
      notifications.show({ message: (e as Error).message });
    } finally {
      setSaving(false);
    }
  };

  return (
    <DetailShell title="Branding" subtitle="Name, appearance and app images.">
      <Box px={20} pb={32}>
        <BrandingForm form={form} setForm={setForm} assets={settings?.assets} previewName={form.app_name || brand.name} previewAccent={form.accent || brand.accent} onAssetChange={async () => { onChanged(); const status = await refetchStatus(); if (status.data) { applyBrand(brandFromStatus(status.data)); qc.setQueryData(keys.status, status.data); } }} />
        <Button mt={16} size="sm" loading={saving} onClick={save}>
          Save branding
        </Button>
      </Box>
    </DetailShell>
  );
}

function AccessDetail({ settings, onChanged }: { settings?: AdminSettings; onChanged: () => void }) {
  const save = async (patch: Partial<AdminSettings> & { set_system_mail?: boolean }) => {
    try {
      await api.put('/admin/settings', {
        allow_registration: patch.allow_registration ?? !!settings?.allow_registration,
        invite_only: patch.invite_only ?? !!settings?.invite_only,
        require_2fa: patch.require_2fa ?? !!settings?.require_2fa,
        feature_calendar: patch.feature_calendar ?? settings?.feature_calendar ?? true,
        feature_ai: patch.feature_ai ?? settings?.feature_ai ?? false,
        feature_pgp: patch.feature_pgp ?? settings?.feature_pgp ?? true,
        feature_shared_mail: patch.feature_shared_mail ?? settings?.feature_shared_mail ?? false,
        feature_public_notes: patch.feature_public_notes ?? settings?.feature_public_notes ?? true,
        set_system_mail: !!patch.set_system_mail,
        system_mail_account_id: patch.set_system_mail
          ? patch.system_mail_account_id ?? null
          : settings?.system_mail_account_id ?? null,
      });
      onChanged();
    } catch (e) {
      notifications.show({ message: (e as Error).message });
    }
  };

  return (
    <DetailShell title="Access" subtitle="Registration, security and invitation email.">
      <Stack gap={20} px={20} pb={32}>
        <RowGroup title="Registration">
          <ListRow
            title="Open registration"
            subtitle="Anyone who can reach this server can create a login"
            chevron={false}
            right={
              <Switch
                checked={!!settings?.allow_registration && !settings?.invite_only}
                onChange={(e) =>
                  save({
                    allow_registration: e.currentTarget.checked,
                    invite_only: e.currentTarget.checked ? false : settings?.invite_only,
                  })
                }
              />
            }
          />
          <ListRow
            title="Invite only"
            subtitle="New people need an invite email from Admin"
            chevron={false}
            right={
              <Switch
                checked={!!settings?.invite_only}
                onChange={(e) =>
                  save({
                    invite_only: e.currentTarget.checked,
                    allow_registration: e.currentTarget.checked ? true : settings?.allow_registration,
                  })
                }
              />
            }
          />
          <ListRow
            title="Require 2FA"
            subtitle="Everyone needs an authenticator or passkey"
            chevron={false}
            right={<Switch checked={!!settings?.require_2fa} onChange={(e) => save({ require_2fa: e.currentTarget.checked })} />}
          />
        </RowGroup>

        <RowGroup title="Suite features" footer="Turn product areas on or off for everyone on this server. Install as a PWA from the browser for a desktop/home-screen app.">
          <ListRow title="Calendar" chevron={false} right={<Switch checked={settings?.feature_calendar !== false} onChange={(e) => save({ feature_calendar: e.currentTarget.checked })} />} />
          <ListRow title="Public notes" subtitle="People can put a note on a page that anyone with the link can read" chevron={false} right={<Switch checked={settings?.feature_public_notes !== false} onChange={(e) => save({ feature_public_notes: e.currentTarget.checked })} />} />
          <ListRow title="PGP encryption" chevron={false} right={<Switch checked={settings?.feature_pgp !== false} onChange={(e) => save({ feature_pgp: e.currentTarget.checked })} />} />
          <ListRow title="AI model for everyone" chevron={false} right={<Switch checked={!!settings?.feature_ai} onChange={(e) => save({ feature_ai: e.currentTarget.checked })} />} />
          <ListRow title="Shared mailboxes" chevron={false} right={<Switch checked={!!settings?.feature_shared_mail} onChange={(e) => save({ feature_shared_mail: e.currentTarget.checked })} />} />
        </RowGroup>

        {settings?.feature_shared_mail ? <SharedMailboxesAdmin /> : null}

        <RowGroup title="Invite email" footer="Invites and verification emails send through this mailbox.">
          <Box px={16} py={14}>
            <Select
              label="Send from"
              placeholder="Pick one of your mailboxes"
              clearable
              data={(settings?.my_accounts ?? []).map((a) => ({ value: String(a.id), label: `${a.name} · ${a.email}` }))}
              value={settings?.system_mail_account_id != null ? String(settings.system_mail_account_id) : null}
              onChange={(v) => save({ set_system_mail: true, system_mail_account_id: v ? Number(v) : null })}
            />
          </Box>
        </RowGroup>
      </Stack>
    </DetailShell>
  );
}

type SharedRow = {
  id: number;
  account_id: number;
  user_id: number;
  can_write: boolean;
  can_send: boolean;
  account_email?: string | null;
  account_name?: string | null;
  user_email?: string | null;
  user_name?: string | null;
};

function SharedMailboxesAdmin() {
  const qc = useQueryClient();
  const { data: rows = [], refetch } = useQuery({
    queryKey: ['admin-shared-mailboxes'],
    queryFn: () => api.get<SharedRow[]>('/admin/shared-mailboxes'),
  });
  const { data: users = [] } = useQuery({
    queryKey: ['admin-users'],
    queryFn: () => api.get<AdminUser[]>('/admin/users'),
  });
  const { data: sync } = useQuery({
    queryKey: ['admin-sync'],
    queryFn: () => api.get<{ accounts: AdminSyncRow[] }>('/admin/sync'),
  });
  const accounts = sync?.accounts ?? [];
  const [form, setForm] = useState({ account_id: '', user_id: '', can_write: true, can_send: true });
  const [busy, setBusy] = useState(false);

  const add = async () => {
    if (!form.account_id || !form.user_id) {
      notifications.show({ color: 'red', message: 'Pick a mailbox and a person' });
      return;
    }
    setBusy(true);
    try {
      await api.post('/admin/shared-mailboxes', {
        account_id: Number(form.account_id),
        user_id: Number(form.user_id),
        can_write: form.can_write,
        can_send: form.can_send,
      });
      notifications.show({ message: 'Mailbox shared' });
      setForm({ account_id: '', user_id: '', can_write: true, can_send: true });
      await refetch();
      void qc.invalidateQueries({ queryKey: ['accounts'] });
    } catch (e) {
      notifications.show({ color: 'red', message: (e as Error).message });
    } finally {
      setBusy(false);
    }
  };

  const remove = (id: number) => {
    modals.openConfirmModal({
      title: 'Remove share?',
      children: <Text size="sm">They will lose access to this mailbox.</Text>,
      labels: { confirm: 'Remove', cancel: 'Cancel' },
      confirmProps: { color: 'red' },
      onConfirm: async () => {
        try {
          await api.del(`/admin/shared-mailboxes/${id}`);
          await refetch();
          void qc.invalidateQueries({ queryKey: ['accounts'] });
          notifications.show({ message: 'Share removed' });
        } catch (e) {
          notifications.show({ color: 'red', message: (e as Error).message });
        }
      },
    });
  };

  return (
    <RowGroup title="Shared mailbox membership" footer="Give people access to someone else's connected mailbox. Write lets them triage; send lets them use its identities.">
      {rows.map((r) => (
        <ListRow
          key={r.id}
          title={`${r.account_name || r.account_email || `Account ${r.account_id}`} → ${r.user_name || r.user_email || `User ${r.user_id}`}`}
          subtitle={`${r.can_write ? 'Write' : 'Read-only'}${r.can_send ? ' · Send' : ''}`}
          danger
          chevron={false}
          onClick={() => remove(r.id)}
          right={<IconTrash size={16} stroke={1.6} />}
        />
      ))}
      {rows.length === 0 && <ListRow title="No shares yet" subtitle="Add a mailbox and person below" chevron={false} />}
      <Box px={16} py={14}>
        <Stack gap={10}>
          <Select
            label="Mailbox"
            placeholder="Pick a connected mailbox"
            searchable
            data={accounts.map((a) => ({ value: String(a.account_id), label: `${a.name} · ${a.email}` }))}
            value={form.account_id || null}
            onChange={(v) => setForm((f) => ({ ...f, account_id: v ?? '' }))}
          />
          <Select
            label="Person"
            placeholder="Who gets access"
            searchable
            data={users.map((u) => ({ value: String(u.id), label: `${u.name} · ${u.email}` }))}
            value={form.user_id || null}
            onChange={(v) => setForm((f) => ({ ...f, user_id: v ?? '' }))}
          />
          <Group gap="lg">
            <Switch label="Can write" checked={form.can_write} onChange={(e) => setForm((f) => ({ ...f, can_write: e.currentTarget.checked }))} />
            <Switch label="Can send" checked={form.can_send} onChange={(e) => setForm((f) => ({ ...f, can_send: e.currentTarget.checked }))} />
          </Group>
          <Button loading={busy} onClick={add} leftSection={<IconUserPlus size={16} />}>
            Share mailbox
          </Button>
        </Stack>
      </Box>
    </RowGroup>
  );
}

function InviteSheet({ opened, onClose, onCreated }: { opened: boolean; onClose: () => void; onCreated: () => void }) {
  const { data: creator } = useMe();
  const [form, setForm] = useState({ name: '', email: '', is_admin: false });
  const [busy, setBusy] = useState(false);
  const [createdUrl, setCreatedUrl] = useState<string | null>(null);

  const create = async (sendEmail: boolean) => {
    setBusy(true);
    try {
      const res = await api.post<InviteCreated>('/admin/invites', {
        ...form,
        send_email: sendEmail,
      });
      setCreatedUrl(res.url);
      await copyText(res.url);
      if (res.mail_error) notifications.show({ title: 'Link ready, email failed', message: res.mail_error });
      else if (sendEmail) notifications.show({ message: 'Invite emailed + link copied' });
      else notifications.show({ message: 'Invite link copied' });
      onCreated();
    } catch (e) {
      notifications.show({ message: (e as Error).message });
    } finally {
      setBusy(false);
    }
  };

  return (
    <Sheet
      opened={opened}
      onClose={() => {
        setCreatedUrl(null);
        setForm({ name: '', email: '', is_admin: false });
        onClose();
      }}
      title="Invite person"
    >
      <Stack gap={14}>
        <Text fz={14} c="dimmed">
          Create a link they can open. Email is optional. Leave it blank for an invite anyone with the link can use.
        </Text>
        <TextInput label="Name" description="Optional" value={form.name} onChange={(e) => setForm({ ...form, name: e.currentTarget.value })} />
        <TextInput
          label="Email"
          description="Optional. Needed only if you want PeltyMail to send the invite for you."
          inputMode="email"
          autoCapitalize="none"
          value={form.email}
          onChange={(e) => setForm({ ...form, email: e.currentTarget.value })}
        />
        <Switch label="Make admin" disabled={!creator?.is_admin} checked={form.is_admin} onChange={(e) => setForm({ ...form, is_admin: e.currentTarget.checked })} />
        {createdUrl && (
          <TextInput label="Invite link" value={createdUrl} readOnly rightSectionWidth={70} rightSection={<Button size="compact-xs" variant="subtle" onClick={() => copyText(createdUrl)}>Copy</Button>} />
        )}
        <Button size="lg" fullWidth loading={busy} onClick={() => create(false)}>
          Create link + copy
        </Button>
        <Button
          size="lg"
          fullWidth
          variant="default"
          loading={busy}
          leftSection={<IconSend size={18} />}
          disabled={!form.email.trim()}
          onClick={() => create(true)}
        >
          Email invite
        </Button>
      </Stack>
    </Sheet>
  );
}

function CreateUserSheet({ opened, onClose, onDone }: { opened: boolean; onClose: () => void; onDone: () => void }) {
  const { data: creator } = useMe();
  const appName = useAppName();
  const [form, setForm] = useState({ name: '', email: '', password: '', is_admin: false });
  const [busy, setBusy] = useState(false);
  return (
    <Sheet opened={opened} onClose={onClose} title="Create with password">
      <Stack gap={14}>
        <Text fz={14} c="dimmed">
          For when you cannot send email. Share the login yourself. They connect their mailbox the first time they sign in.
        </Text>
        <TextInput label="Name" value={form.name} onChange={(e) => setForm({ ...form, name: e.currentTarget.value })} />
        <TextInput label="Login email" description={`How they sign into ${appName}`} value={form.email} onChange={(e) => setForm({ ...form, email: e.currentTarget.value })} inputMode="email" autoCapitalize="none" />
        <PasswordInput label="Temporary password" value={form.password} onChange={(e) => setForm({ ...form, password: e.currentTarget.value })} />
        <Switch label="Make admin" disabled={!creator?.is_admin} checked={form.is_admin} onChange={(e) => setForm({ ...form, is_admin: e.currentTarget.checked })} />
        <Button
          size="lg"
          fullWidth
          loading={busy}
          disabled={!form.name.trim() || !form.email.trim() || form.password.length < 8}
          onClick={async () => {
            setBusy(true);
            try {
              await api.post('/admin/users', form);
              setForm({ name: '', email: '', password: '', is_admin: false });
              notifications.show({ message: 'Login created' });
              onDone();
            } catch (e) {
              notifications.show({ message: (e as Error).message });
            } finally {
              setBusy(false);
            }
          }}
        >
          Create login
        </Button>
      </Stack>
    </Sheet>
  );
}

function BrandingForm({
  form,
  setForm,
  assets,
  previewName,
  previewAccent,
  onAssetChange,
}: {
  form: { app_name: string; short_name: string; description: string; accent: string };
  setForm: (f: typeof form) => void;
  assets?: BrandAssets;
  previewName: string;
  previewAccent: string;
  onAssetChange: () => Promise<void>;
}) {
  const scheme = useComputedColorScheme('dark');
  const previewLogo =
    scheme === 'dark'
      ? assets?.logo_dark
        ? `/api/branding/logo-dark?v=${assets.logo_dark}`
        : '/brand/logo-mono-dark.png'
      : assets?.logo_light
        ? `/api/branding/logo-light?v=${assets.logo_light}`
        : '/brand/logo-mono-light.png';

  return (
    <Stack gap={14} className="pm-branding-form">
      <Group gap={12} wrap="nowrap" style={{ padding: '12px 14px', borderRadius: 14, background: 'var(--pm-sunken)' }}>
        <img src={previewLogo} alt="" height={28} style={{ display: 'block', width: 'auto' }} />
        <Text fw={700} fz={17} style={{ letterSpacing: '-0.03em', flex: 1 }} lineClamp={1}>
          {previewName || 'App name'}
        </Text>
        <span aria-hidden style={{ width: 22, height: 22, borderRadius: 999, background: previewAccent || '#0a84ff', flexShrink: 0 }} />
      </Group>
      <div className="pm-branding-names">
      <TextInput label="App name" value={form.app_name} onChange={(e) => setForm({ ...form, app_name: e.currentTarget.value })} maxLength={64} />
      <TextInput label="Short name" description="Home Screen / PWA" value={form.short_name} onChange={(e) => setForm({ ...form, short_name: e.currentTarget.value })} maxLength={32} />
      </div>
      <Textarea label="SEO description" value={form.description} onChange={(e) => setForm({ ...form, description: e.currentTarget.value })} maxLength={200} minRows={2} autosize />
      <ColorInput label="Accent" value={form.accent} onChange={(v) => setForm({ ...form, accent: v })} format="hex" swatches={['#0a84ff', '#007aff', '#30d158', '#ff9f0a', '#ff453a', '#bf5af2']} />
      <Stack gap={10} className="pm-branding-assets">
        <Text fz={13} fw={600}>
          Images
        </Text>
        <BrandUpload kind="logo-light" label="Logo (light)" version={assets?.logo_light} onChange={onAssetChange} />
        <BrandUpload kind="logo-dark" label="Logo (dark)" version={assets?.logo_dark} onChange={onAssetChange} />
        <BrandUpload kind="favicon" label="Favicon" version={assets?.favicon} onChange={onAssetChange} />
        <BrandUpload kind="icon" label="App icon" version={assets?.icon} onChange={onAssetChange} />
      </Stack>
    </Stack>
  );
}

function BrandUpload({ kind, label, version, onChange }: { kind: string; label: string; version: number | null | undefined; onChange: () => Promise<void> }) {
  const input = useRef<HTMLInputElement>(null);
  const [busy, setBusy] = useState(false);
  const preview = version ? `/api/branding/${kind}?v=${version}` : null;
  return (
    <Group justify="space-between" wrap="nowrap" gap={12} className="pm-branding-upload">
      <Group gap={10} wrap="nowrap" style={{ minWidth: 0 }}>
        <span style={{ width: 40, height: 40, borderRadius: 10, background: 'var(--pm-surface)', display: 'grid', placeItems: 'center', overflow: 'hidden', flexShrink: 0 }}>
          {preview ? <img src={preview} alt="" style={{ maxWidth: '100%', maxHeight: '100%' }} /> : <IconPhoto size={18} stroke={1.75} />}
        </span>
        <div style={{ minWidth: 0 }}>
          <Text fz={14} fw={600}>{label}</Text>
          <Text fz={12} c="dimmed">{version ? 'Custom' : 'Default'}</Text>
        </div>
      </Group>
      <Group gap={6} wrap="nowrap">
        <Button size="xs" variant="default" loading={busy} onClick={() => input.current?.click()}>{version ? 'Change' : 'Upload'}</Button>
        {version ? (
          <Button size="xs" variant="subtle" color="gray" loading={busy} onClick={async () => { setBusy(true); try { await api.del(`/admin/branding/${kind}`); await onChange(); } catch (e) { notifications.show({ message: (e as Error).message }); } finally { setBusy(false); } }}>Remove</Button>
        ) : null}
      </Group>
      <input ref={input} type="file" accept="image/png,image/jpeg,image/webp,image/gif" hidden onChange={async (e) => {
        const f = e.target.files?.[0];
        if (!f) return;
        setBusy(true);
        try {
          await api.upload(`/admin/branding/${kind}`, f);
          await onChange();
          notifications.show({ message: `${label} updated` });
        } catch (err) {
          notifications.show({ message: (err as Error).message });
        } finally {
          setBusy(false);
          if (input.current) input.current.value = '';
        }
      }} />
    </Group>
  );
}

function PaneList({ title, subtitle, search, onSearch, actions, children }: { title: string; subtitle?: string; search?: string; onSearch?: (v: string) => void; actions?: ReactNode; children: ReactNode }) {
  return (
    <div className="pm-admin-list">
      <header className="pm-admin-list-head">
        <div style={{ flex: 1, minWidth: 0 }}>
          <Title order={2} fz={22} style={{ letterSpacing: '-0.03em' }}>{title}</Title>
          {subtitle && <Text fz={13} c="dimmed">{subtitle}</Text>}
        </div>
        {actions && <Group gap={6}>{actions}</Group>}
      </header>
      {onSearch && (
        <Box px={12} pb={8}>
          <TextInput placeholder="Search" value={search} onChange={(e) => onSearch(e.currentTarget.value)} size="sm" />
        </Box>
      )}
      <div className="pm-admin-list-body pm-scroll">{children}</div>
    </div>
  );
}

function DetailShell({ title, subtitle, avatar, onBack, actions, children }: { title: string; subtitle?: string; avatar?: ReactNode; onBack?: () => void; actions?: ReactNode; children: ReactNode }) {
  return (
    <div className="pm-admin-detail pm-scroll">
      <header className="pm-admin-detail-head">
        {avatar}
        <div style={{ flex: 1, minWidth: 0 }}>
          {onBack && (
            <button type="button" className="pm-settings-back" onClick={onBack} style={{ marginBottom: 8 }}>
              Back
            </button>
          )}
          <Title order={2} fz={24} style={{ letterSpacing: '-0.03em' }}>{title}</Title>
          {subtitle && <Text fz={14} c="dimmed" truncate>{subtitle}</Text>}
        </div>
        {actions}
      </header>
      {children}
    </div>
  );
}

function EmptyDetail({ title, text, action }: { title: string; text: string; action?: ReactNode }) {
  return (
    <div className="pm-admin-detail" style={{ display: 'grid', placeItems: 'center', padding: 32 }}>
      <Stack maw={360} gap={12} style={{ textAlign: 'center' }}>
        <Title order={3} fz={22} style={{ letterSpacing: '-0.03em' }}>{title}</Title>
        <Text fz={14} c="dimmed">{text}</Text>
        {action && <Box mt={8}>{action}</Box>}
      </Stack>
    </div>
  );
}

function Empty({ text }: { text: string }) {
  return (
    <Box px={16} py={24}>
      <Text fz={14} c="dimmed" ta="center">{text}</Text>
    </Box>
  );
}

function Stat({ label, value }: { label: string; value: ReactNode }) {
  return (
    <div className="pm-admin-stat">
      <Text fz={11} c="dimmed" tt="uppercase" style={{ letterSpacing: '0.05em' }}>{label}</Text>
      <Text fw={700} fz={22} style={{ letterSpacing: '-0.03em' }}>{value}</Text>
    </div>
  );
}

function StatusChip({ user }: { user: Pick<AdminUser, 'accounts' | 'is_admin' | 'admin_role'> }) {
  const { data: roles } = useRoles();
  const role = user.is_admin ? 'admin' : user.admin_role || 'member';
  const label = roles?.find((r) => r.id === role)?.name || (role === 'admin' ? 'Admin' : role === 'member' ? null : 'Custom role');
  if (label) return <span className="pm-admin-chip pm-admin-chip-ok">{label}</span>;
  if (user.accounts > 0) {
    return <span className="pm-admin-chip pm-admin-chip-ok">{user.is_admin ? 'Admin' : 'Active'}</span>;
  }
  return <span className="pm-admin-chip pm-admin-chip-warn">{user.is_admin ? 'Admin · waiting' : 'Waiting'}</span>;
}
