import { useEffect, useRef, useState, type ReactNode } from 'react';
import {
  Box,
  Button,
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
import { Circle, Group as RowGroup, ListRow, Logo, Sheet } from '../components/ui';

type Section = 'people' | 'invites' | 'server' | 'branding' | 'access';

const SECTIONS: { id: Section; label: string; icon: typeof IconUsers }[] = [
  { id: 'people', label: 'People', icon: IconUsers },
  { id: 'invites', label: 'Invites', icon: IconMail },
  { id: 'server', label: 'Server', icon: IconServer },
  { id: 'branding', label: 'Branding', icon: IconPalette },
  { id: 'access', label: 'Access', icon: IconShieldLock },
];

function useAdminQueries(enabled: boolean) {
  const users = useQuery({
    queryKey: ['admin-users'],
    queryFn: () => api.get<AdminUser[]>('/admin/users'),
    enabled,
  });
  const invites = useQuery({
    queryKey: ['admin-invites'],
    queryFn: () => api.get<AdminInvite[]>('/admin/invites'),
    enabled,
  });
  const overview = useQuery({
    queryKey: ['admin-overview'],
    queryFn: () => api.get<AdminOverview>('/admin/overview'),
    enabled,
  });
  const settings = useQuery({
    queryKey: ['admin-settings'],
    queryFn: () => api.get<AdminSettings>('/admin/settings'),
    enabled,
  });
  const sync = useQuery({
    queryKey: ['admin-sync'],
    queryFn: () => api.get<{ accounts: AdminSyncRow[] }>('/admin/sync'),
    enabled,
    refetchInterval: 8_000,
  });
  return { users, invites, overview, settings, sync };
}

export function AdminPage() {
  const navigate = useNavigate();
  const { section: sectionParam, id: idParam } = useParams();
  const section = (SECTIONS.some((s) => s.id === sectionParam) ? sectionParam : 'people') as Section;
  const selectedId = idParam ? Number(idParam) : null;
  const { data: me, isLoading: meLoading } = useMe();
  const desktop = useIsDesktop();
  const q = useAdminQueries(!!me?.is_admin);
  const [inviteOpen, setInviteOpen] = useState(false);
  const [createOpen, setCreateOpen] = useState(false);

  useEffect(() => {
    if (!sectionParam || !SECTIONS.some((s) => s.id === sectionParam)) {
      navigate('/admin/people', { replace: true });
    }
  }, [sectionParam, navigate]);

  if (meLoading) return null;
  if (!me?.is_admin) return <Navigate to="/" replace />;

  const go = (s: Section, id?: number | null) => {
    if (id) navigate(`/admin/${s}/${id}`);
    else navigate(`/admin/${s}`);
  };

  const list = (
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
        q.users.refetch();
        q.invites.refetch();
        q.overview.refetch();
        q.settings.refetch();
        q.sync.refetch();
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
          {SECTIONS.map((s) => {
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
        <OfflineBanner />
        <div className="pm-admin-shell">
          {desktop ? (
            <div
              className="pm-mail-split"
              data-reader={selectedId || section === 'server' || section === 'branding' || section === 'access' ? 'open' : 'closed'}
            >
              <section className="pm-mail-pane pm-mail-pane-list">{list}</section>
              <section className="pm-mail-pane pm-mail-pane-reader">{detail}</section>
            </div>
          ) : selectedId || section === 'server' || section === 'branding' || section === 'access' ? (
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
  const needle = q.trim().toLowerCase();

  if (section === 'people') {
    const rows = users.filter((u) => !needle || `${u.name} ${u.email}`.toLowerCase().includes(needle));
    return (
      <PaneList
        title="People"
        subtitle={overview ? `${overview.waiting_for_mailbox} waiting for email` : undefined}
        search={q}
        onSearch={setQ}
        actions={
          <>
            <Circle label="Invite" primary onClick={onInvite}>
              <IconSend size={18} />
            </Circle>
            <Circle label="Create with password" onClick={onCreate}>
              <IconUserPlus size={18} />
            </Circle>
          </>
        }
      >
        {rows.map((u) => (
          <button key={u.id} type="button" className="pm-admin-row" data-active={selectedId === u.id} onClick={() => onSelect(u.id)}>
            <span className="pm-admin-row-av">{u.name.slice(0, 1).toUpperCase()}</span>
            <span className="pm-admin-row-body">
              <span className="pm-admin-row-title">{u.name}</span>
              <span className="pm-admin-row-sub">{u.email}</span>
            </span>
            <StatusChip user={u} />
          </button>
        ))}
        {rows.length === 0 && <Empty text="No people match" />}
      </PaneList>
    );
  }

  if (section === 'invites') {
    const pending = invites.filter((i) => !i.accepted_at);
    const rows = pending.filter((i) => !needle || `${i.name} ${i.email}`.toLowerCase().includes(needle));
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
        {rows.map((i) => (
          <button key={i.id} type="button" className="pm-admin-row" data-active={selectedId === i.id} onClick={() => onSelect(i.id)}>
            <span className="pm-admin-row-av">{(i.name || i.email || 'L').slice(0, 1).toUpperCase()}</span>
            <span className="pm-admin-row-body">
              <span className="pm-admin-row-title">{i.name || i.email || 'Open invite link'}</span>
              <span className="pm-admin-row-sub">{i.email || 'Anyone with the link'}{i.is_admin ? ' · admin' : ''}</span>
            </span>
            <span className="pm-admin-chip">Pending</span>
          </button>
        ))}
        {rows.length === 0 && <Empty text="No pending invites" />}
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
  return <AccessDetail settings={settings} onChanged={onRefresh} />;
}

function PersonDetail({ id, meId, onBack, onChanged }: { id: number; meId: number; onBack?: () => void; onChanged: () => void }) {
  const navigate = useNavigate();
  const appName = useAppName();
  const { data, refetch, isLoading } = useQuery({
    queryKey: ['admin-user', id],
    queryFn: () => api.get<AdminUserDetail>(`/admin/users/${id}`),
  });
  const [pw, setPw] = useState('');
  const [busy, setBusy] = useState(false);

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
      subtitle={data.email}
      onBack={onBack}
      actions={
        id !== meId ? (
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
      <Stack gap={20} px={20} pb={32}>
        <Group gap={8}>
          <StatusChip user={data} />
          {!data.email_verified && <span className="pm-admin-chip pm-admin-chip-warn">Unverified</span>}
        </Group>

        <RowGroup title="Mailboxes">
          {data.accounts_list.length === 0 ? (
            <Box px={16} py={14}>
              <Text fz={14} c="dimmed">
                Waiting to connect an email on {appName}.
              </Text>
              <Button mt={12} size="sm" variant="default" loading={busy} onClick={() => api.post(`/admin/users/${id}/remind`).then(() => notifications.show({ message: 'Reminder sent' })).catch((e) => notifications.show({ message: (e as Error).message }))}>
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
            title="Admin"
            subtitle="Can manage people, invites and this server"
            chevron={false}
            right={
              <Switch
                checked={data.is_admin}
                disabled={id === meId || busy}
                onChange={(e) => patch({ is_admin: e.currentTarget.checked }, e.currentTarget.checked ? 'Made admin' : 'Admin removed')}
              />
            }
          />
          {!data.email_verified && (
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

        <RowGroup title="Password">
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
        </RowGroup>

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
          {data.sessions.length > 0 && (
            <Box px={16} py={12}>
              <Button
                size="xs"
                variant="default"
                onClick={async () => {
                  await api.post(`/admin/users/${id}/revoke-sessions`);
                  notifications.show({ message: 'All sessions revoked' });
                  refetch();
                }}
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
    <DetailShell title={title} subtitle={open ? 'Anyone with the link · picks their own login email' : invite.email} onBack={onBack}>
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
          <Button loading={busy} variant="default" onClick={() => regenerate(false)}>
            New link + copy
          </Button>
          {!open && (
            <Button loading={busy} leftSection={<IconSend size={16} />} onClick={() => regenerate(true)}>
              Email again
            </Button>
          )}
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
    <DetailShell title="Server">
      <Stack gap={20} px={20} pb={32}>
        <div className="pm-admin-stats">
          <Stat label="People" value={overview?.users ?? '—'} />
          <Stat label="Mailboxes" value={overview?.accounts ?? '—'} />
          <Stat label="IDLE live" value={overview?.idle_running ?? '—'} />
          <Stat label="Pending invites" value={overview?.pending_invites ?? '—'} />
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
                  {a.total ? `${a.done}/${a.total}` : '—'}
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
    <DetailShell title="Branding">
      <Box px={20} pb={32}>
        <BrandingForm form={form} setForm={setForm} assets={settings?.assets} previewName={form.app_name || brand.name} previewAccent={form.accent || brand.accent} onAssetChange={async () => { onChanged(); const status = await refetchStatus(); if (status.data) { applyBrand(brandFromStatus(status.data)); qc.setQueryData(keys.status, status.data); } }} />
        <Button mt={16} loading={saving} onClick={save}>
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
    <DetailShell title="Access">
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

function InviteSheet({ opened, onClose, onCreated }: { opened: boolean; onClose: () => void; onCreated: () => void }) {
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
          Create a link they can open. Email is optional — leave it blank for a shareable open invite.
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
        <Switch label="Make admin" checked={form.is_admin} onChange={(e) => setForm({ ...form, is_admin: e.currentTarget.checked })} />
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
  const appName = useAppName();
  const [form, setForm] = useState({ name: '', email: '', password: '', is_admin: false });
  const [busy, setBusy] = useState(false);
  return (
    <Sheet opened={opened} onClose={onClose} title="Create with password">
      <Stack gap={14}>
        <Text fz={14} c="dimmed">
          For when you cannot send email. Share the login yourself — they still connect their mailbox on first sign-in.
        </Text>
        <TextInput label="Name" value={form.name} onChange={(e) => setForm({ ...form, name: e.currentTarget.value })} />
        <TextInput label="Login email" description={`How they sign into ${appName}`} value={form.email} onChange={(e) => setForm({ ...form, email: e.currentTarget.value })} inputMode="email" autoCapitalize="none" />
        <PasswordInput label="Temporary password" value={form.password} onChange={(e) => setForm({ ...form, password: e.currentTarget.value })} />
        <Switch label="Make admin" checked={form.is_admin} onChange={(e) => setForm({ ...form, is_admin: e.currentTarget.checked })} />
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
    <Stack gap={14}>
      <Group gap={12} wrap="nowrap" style={{ padding: '12px 14px', borderRadius: 14, background: 'var(--pm-sunken)' }}>
        <img src={previewLogo} alt="" height={28} style={{ display: 'block', width: 'auto' }} />
        <Text fw={700} fz={17} style={{ letterSpacing: '-0.03em', flex: 1 }} lineClamp={1}>
          {previewName || 'App name'}
        </Text>
        <span aria-hidden style={{ width: 22, height: 22, borderRadius: 999, background: previewAccent || '#0a84ff', flexShrink: 0 }} />
      </Group>
      <TextInput label="App name" value={form.app_name} onChange={(e) => setForm({ ...form, app_name: e.currentTarget.value })} maxLength={64} />
      <TextInput label="Short name" description="Home Screen / PWA" value={form.short_name} onChange={(e) => setForm({ ...form, short_name: e.currentTarget.value })} maxLength={32} />
      <Textarea label="SEO description" value={form.description} onChange={(e) => setForm({ ...form, description: e.currentTarget.value })} maxLength={200} minRows={2} autosize />
      <ColorInput label="Accent" value={form.accent} onChange={(v) => setForm({ ...form, accent: v })} format="hex" swatches={['#0a84ff', '#007aff', '#30d158', '#ff9f0a', '#ff453a', '#bf5af2']} />
      <Stack gap={10}>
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
    <Group justify="space-between" wrap="nowrap" gap={12}>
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

function DetailShell({ title, subtitle, onBack, actions, children }: { title: string; subtitle?: string; onBack?: () => void; actions?: ReactNode; children: ReactNode }) {
  return (
    <div className="pm-admin-detail pm-scroll">
      <header className="pm-admin-detail-head">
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

function StatusChip({ user }: { user: Pick<AdminUser, 'accounts' | 'is_admin'> }) {
  if (user.accounts > 0) {
    return <span className="pm-admin-chip pm-admin-chip-ok">{user.is_admin ? 'Admin' : 'Active'}</span>;
  }
  return <span className="pm-admin-chip pm-admin-chip-warn">{user.is_admin ? 'Admin · waiting' : 'Waiting'}</span>;
}
