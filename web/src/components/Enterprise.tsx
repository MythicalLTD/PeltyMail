import { useEffect, useState } from 'react';
import { Badge, Button, Checkbox, Group, Select, Stack, Switch, Text, Textarea, TextInput, Title } from '@mantine/core';
import { useQuery, useQueryClient } from '@tanstack/react-query';
import { notifications } from '@mantine/notifications';
import { modals } from '@mantine/modals';
import { api, type AdminUser } from '../lib/api';
import { useMe } from '../hooks/data';
import { Circle, Group as RowGroup, ListRow, PersonAvatar } from './ui';
import { useNavigate, useParams } from 'react-router';
import { IconPlus, IconShieldLock } from '@tabler/icons-react';

const ROLE_OPTIONS = [
  { value: 'admin', label: 'Administrator' }, { value: 'manager', label: 'People manager' },
  { value: 'support', label: 'Support' }, { value: 'auditor', label: 'Auditor' }, { value: 'member', label: 'Member' },
];
interface AdminRole { id: string; name: string; description: string; permissions: string[]; builtin: boolean }
export function useRoles(enabled = true) {
  return useQuery({ queryKey: ['admin-roles'], queryFn: () => api.get<AdminRole[]>('/admin/roles'), enabled });
}
const PERMISSION_LABELS: Record<string, string> = {
  'people.read': 'View people', 'people.manage': 'Edit people and reset passwords', 'sessions.manage': 'Revoke sessions and devices',
  'invites.read': 'View invitations', 'invites.manage': 'Manage invitations', 'server.read': 'View server health', 'server.manage': 'Manage updates and restart',
  'branding.manage': 'Manage branding', 'access.manage': 'Manage registration and security', 'audit.read': 'Read audit logs', 'roles.manage': 'Manage and assign roles (administrators only)', 'sso.manage': 'Manage SSO',
  'shared_mail.read': 'View shared mailboxes', 'shared_mail.manage': 'Manage shared mailbox membership', 'notes.manage': 'Manage internal message notes',
};
const ROLE_DESCRIPTIONS: Record<string, string> = {
  admin: 'Full access to people, security and server settings',
  manager: 'Manage members, invitations and member sessions',
  support: 'View people and server health; revoke member sessions',
  auditor: 'Read administrative audit logs',
  member: 'Personal mailboxes only; no administrative access',
};
export function UserRoleSelect({ user, onChanged }: { user: { id: number; is_admin: boolean; admin_role?: string }; onChanged: () => void }) {
  const { data: me } = useMe();
  const roles = useRoles(!!me?.is_admin || !!me?.permissions?.includes('people.read'));
  const options = roles.data?.map((r) => ({ value: r.id, label: r.name })) ?? ROLE_OPTIONS;
  const qc = useQueryClient();
  const [busy, setBusy] = useState(false);
  const value = user.is_admin ? 'admin' : user.admin_role || 'member';
  if (!me?.is_admin) return <Text size="sm">{options.find((r) => r.value === value)?.label || value}</Text>;
  return <Select aria-label="User role" w={180} size="xs" allowDeselect={false} value={value} data={options} disabled={busy || roles.isPending || roles.isError || me.id === user.id} onChange={(role) => {
    if (!role || role === value) return;
    modals.openConfirmModal({ title: `Assign ${options.find((r) => r.value === role)?.label}?`, children: <Text size="sm">The new permissions apply to this user's next request, including existing sessions.</Text>, labels: { confirm: 'Assign role', cancel: 'Cancel' }, onConfirm: async () => {
      setBusy(true);
      try {
        await api.put(`/admin/users/${user.id}/role`, { role });
        await Promise.all([qc.invalidateQueries({ queryKey: ['admin-users'] }), qc.invalidateQueries({ queryKey: ['admin-user', user.id] }), qc.invalidateQueries({ queryKey: ['admin-overview'] })]);
        onChanged(); notifications.show({ message: 'Role updated' });
      } catch (e) { notifications.show({ color: 'red', message: (e as Error).message }); }
      finally { setBusy(false); }
    } });
  }} />;
}

export function RolesPanel({ pane = 'detail' }: { pane?: 'list' | 'detail' }) {
  const roles = useRoles();
  const users = useQuery({ queryKey: ['admin-users'], queryFn: () => api.get<AdminUser[]>('/admin/users') });
  const [search, setSearch] = useState('');
  const { id: selectedRole } = useParams();
  const qc = useQueryClient();
  const navigate = useNavigate();
  const setSelectedRole = (id: string) => navigate(`/admin/roles/${id}`);
  const role = roles.data?.find((r) => r.id === selectedRole);
  const matching = roles.data?.filter((r) => `${r.name} ${r.description}`.toLowerCase().includes(search.trim().toLowerCase())) ?? [];
  const members = users.data?.filter((u) => (u.is_admin ? 'admin' : u.admin_role || 'member') === selectedRole) ?? [];
  if (pane === 'list') return <div className="pm-admin-list">
    <header className="pm-admin-list-head"><div style={{ flex: 1 }}><Title order={2} fz={22}>Roles & permissions</Title><Text size="sm" c="dimmed">{roles.data?.length ?? 0} roles</Text></div><Circle label="Create role" primary onClick={() => setSelectedRole('new')}><IconPlus size={18} /></Circle></header>
    <div style={{ padding: '0 12px 8px' }}><TextInput aria-label="Search roles" placeholder="Search roles" value={search} onChange={(e) => setSearch(e.currentTarget.value)} /></div>
    <div className="pm-admin-list-body pm-scroll">
      {roles.isPending && <Text p={16} size="sm" c="dimmed">Loading roles…</Text>}
      {roles.isError && <Stack p={16}><Text c="red" role="alert" size="sm">{roles.error.message}</Text><Button size="xs" onClick={() => roles.refetch()}>Retry</Button></Stack>}
      {matching.map((r) => <button key={r.id} type="button" className="pm-admin-row" data-active={selectedRole === r.id} onClick={() => setSelectedRole(r.id)}>
        <span className="pm-admin-row-av"><IconShieldLock size={18} /></span><span className="pm-admin-row-body"><span className="pm-admin-row-title">{r.name}</span><span className="pm-admin-row-sub">{r.description || ROLE_DESCRIPTIONS[r.id] || 'Custom role'}</span><span className="pm-admin-row-meta">{r.permissions.length} permissions · {r.builtin ? 'Built-in' : 'Custom'}</span></span>
        <span className="pm-count">{users.data?.filter((u) => (u.is_admin ? 'admin' : u.admin_role || 'member') === r.id).length ?? 0}</span>
      </button>)}
      {roles.data && !matching.length && <Text p={16} size="sm" c="dimmed">No roles match.</Text>}
    </div>
  </div>;
  if (!selectedRole) return <div className="pm-admin-detail" style={{ display: 'grid', placeItems: 'center', padding: 32 }}><Stack maw={360} align="center" gap={12}><IconShieldLock size={28} /><Title order={3} fz={22}>Select a role</Title><Text size="sm" c="dimmed" ta="center">Review permissions and assigned people, or create a role.</Text><Button size="sm" onClick={() => setSelectedRole('new')}>Create role</Button></Stack></div>;
  return <div className="pm-admin-detail pm-scroll">
    <header className="pm-admin-detail-head"><div><button type="button" className="pm-settings-back pm-role-mobile-back" onClick={() => navigate('/admin/roles')}>Back to roles</button><Title order={2} fz={24}>{selectedRole === 'new' ? 'Create role' : role?.name || 'Role'}</Title><Text size="sm" c="dimmed">{role?.description || (role ? ROLE_DESCRIPTIONS[role.id] : '')}</Text></div></header>
    <Stack px={20} pb={32} gap={18}>
    {(roles.isPending || users.isPending) && <Text size="sm">Loading roles…</Text>}
    {(roles.isError || users.isError) && <Stack gap={8}><Text role="alert" c="red" size="sm">{roles.error?.message || users.error?.message}</Text><Group><Button variant="default" size="xs" onClick={() => { roles.refetch(); users.refetch(); }}>Retry</Button></Group></Stack>}
        {selectedRole === 'new' ? <CreateRole key="new" onCancel={() => navigate('/admin/roles')} onCreated={async (created) => {
          await qc.invalidateQueries({ queryKey: ['admin-roles'] }); setSearch(''); setSelectedRole(created.id);
        }} /> : role ? <Stack gap={18}>
          <RowGroup title="Permissions" footer={role.builtin ? 'Built-in roles have fixed permissions.' : 'Permissions are enforced by the server on each request.'}>
            {Object.entries(PERMISSION_LABELS).map(([permission, label]) => <ListRow key={permission} title={label} chevron={false} right={<Checkbox aria-label={label} checked={role.permissions.includes(permission)} readOnly tabIndex={-1} />} />)}
          </RowGroup>
          <RowGroup title={`People with this role (${members.length})`} footer="Assign roles here or open a person in People. Your own role is protected.">
            {members.map((u) => <ListRow key={u.id} avatar={<PersonAvatar person={u} />} title={u.name} subtitle={u.email} chevron={false} right={<UserRoleSelect user={u} onChanged={() => {}} />} />)}
            {!members.length && <Text size="sm" c="dimmed" p={14}>No one has this role yet.</Text>}
          </RowGroup>
          <Group><Button variant="default" size="sm" onClick={() => navigate('/admin/people')}>Manage people</Button></Group>
        </Stack> : !roles.isPending && !roles.isError ? <Text size="sm" c="dimmed">This role no longer exists.</Text> : null}
  </Stack></div>;
}

function CreateRole({ onCreated, onCancel }: { onCreated: (role: AdminRole) => Promise<void>; onCancel: () => void }) {
  const [name, setName] = useState('');
  const [description, setDescription] = useState('');
  const [permissions, setPermissions] = useState<string[]>([]);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const toggle = (permission: string, checked: boolean) => {
    const next = new Set(permissions);
    if (checked) next.add(permission); else next.delete(permission);
    const pairs = [['people.manage', 'people.read'], ['sessions.manage', 'people.read'], ['invites.manage', 'invites.read'], ['server.manage', 'server.read']];
    for (const [write, read] of pairs) {
      if (checked && next.has(write)) next.add(read);
      if (!checked && permission === read) next.delete(write);
    }
    setPermissions([...next]);
  };
  return <form onSubmit={async (e) => {
    e.preventDefault(); if (!name.trim() || busy) return; setBusy(true); setError(null);
    try { const role = await api.post<AdminRole>('/admin/roles', { name: name.trim(), description, permissions }); await onCreated(role); notifications.show({ message: 'Role created. Assign it from People.' }); }
    catch (e) { setError((e as Error).message); }
    finally { setBusy(false); }
  }}><Stack gap={18}>
    <Text size="sm" c="dimmed">Choose exactly what this role can do.</Text>
    <TextInput label="Role name" value={name} onChange={(e) => setName(e.currentTarget.value)} maxLength={64} required disabled={busy} />
    <TextInput label="Description" value={description} onChange={(e) => setDescription(e.currentTarget.value)} maxLength={300} disabled={busy} />
    <RowGroup title="Permissions" footer="Role creation and assignment are reserved for administrators. Delegated roles cannot modify privileged accounts.">
      {Object.entries(PERMISSION_LABELS).map(([permission, label]) => <ListRow key={permission} title={label} chevron={false} right={<Checkbox aria-label={label} checked={permissions.includes(permission)} disabled={busy || permission === 'roles.manage'} onChange={(e) => toggle(permission, e.currentTarget.checked)} />} />)}
    </RowGroup>
    {error && <Text size="sm" c="red" role="alert">{error}</Text>}
    <Group><Button type="submit" size="sm" loading={busy} disabled={!name.trim()}>Create role</Button><Button size="sm" variant="default" disabled={busy} onClick={onCancel}>Cancel</Button></Group>
  </Stack></form>;
}

interface Policy { enabled: string[]; auto_register: boolean; allowed_domains: string[] }
interface SsoConfig { policy: Policy; providers: { id: string; name: string; configured: boolean; callback: string }[] }
const PROVIDER_NAMES: Record<string, string> = { google: 'Google', microsoft: 'Microsoft Entra ID', github: 'GitHub', oidc: 'OpenID Connect' };
export function SsoPanel() {
  const config = useQuery({ queryKey: ['admin-sso'], queryFn: () => api.get<SsoConfig>('/admin/sso') });
  const [draft, setDraft] = useState<Policy | null>(null);
  const [domains, setDomains] = useState('');
  const [busy, setBusy] = useState(false);
  const qc = useQueryClient();
  useEffect(() => { if (config.data) { setDraft(config.data.policy); setDomains(config.data.policy.allowed_domains.join('\n')); } }, [config.data]);
  if (config.isPending) return <Text px={20} size="sm">Loading SSO settings…</Text>;
  if (config.isError) return <Stack px={20}><Text c="red" role="alert">{config.error.message}</Text><Button onClick={() => config.refetch()}>Retry</Button></Stack>;
  if (!draft || !config.data) return null;
  const save = async () => {
    setBusy(true);
    try {
      const result = await api.put<SsoConfig>('/admin/sso', { ...draft, allowed_domains: domains.split(/[\s,]+/).filter(Boolean) });
      qc.setQueryData(['admin-sso'], result);
      await qc.invalidateQueries({ queryKey: ['oauth-providers'] });
      notifications.show({ message: 'SSO policy saved' });
    } catch (e) { notifications.show({ color: 'red', message: (e as Error).message }); }
    finally { setBusy(false); }
  };
  return <Stack px={20} pb={32} gap={18}>
    <Text size="sm" c="dimmed">Configure provider credentials in the server environment, then enable sign-in here. Password and passkey sign-in stay available.</Text>
    {config.data.providers.map((p) => <section key={p.id} className="pm-role-card">
      <Group justify="space-between"><Text fw={600} size="sm">{PROVIDER_NAMES[p.id]}{p.id === 'oidc' && p.configured ? ` · ${p.name}` : ''}</Text><Badge color={p.configured ? 'teal' : 'gray'} variant="light">{p.configured ? 'Configured' : 'Credentials needed'}</Badge></Group>
      <Checkbox label="Enable sign-in" disabled={!p.configured || busy} checked={p.configured && draft.enabled.includes(p.id)} onChange={(e) => setDraft({ ...draft, enabled: e.currentTarget.checked ? [...draft.enabled, p.id] : draft.enabled.filter((id) => id !== p.id) })} />
      <TextInput label="Callback URL" value={p.callback} readOnly />
      {!p.configured && <Text size="xs" c="dimmed">Set PELTYMAIL_{p.id.toUpperCase()}_CLIENT_ID and PELTYMAIL_{p.id.toUpperCase()}_CLIENT_SECRET{p.id === 'oidc' ? ', plus PELTYMAIL_OIDC_ISSUER' : ''}, then restart the server.</Text>}
    </section>)}
    <Switch label="Create accounts on first SSO sign-in" description="New accounts receive the Member role. This explicitly permits SSO provisioning even when registration is invite only." checked={draft.auto_register} disabled={busy} onChange={(e) => setDraft({ ...draft, auto_register: e.currentTarget.checked })} />
    <Textarea label="Allowed email domains" description="One domain per line. Leave empty to allow all. Restricted domains require a verified email from the provider." placeholder="example.com" value={domains} onChange={(e) => setDomains(e.currentTarget.value)} minRows={3} autosize />
    <Text size="xs" c="dimmed">Domain restrictions apply to all SSO sign-ins and new identity connections, including existing accounts. Mailbox OAuth connections are independent.</Text>
    <Group><Button size="sm" loading={busy} onClick={save}>Save SSO policy</Button></Group>
  </Stack>;
}
