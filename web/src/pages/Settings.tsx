import { useEffect, useState, type ReactNode } from 'react';
import { Box, Button, Group, PasswordInput, SegmentedControl, Stack, Switch, Text, TextInput, Title, useMantineColorScheme } from '@mantine/core';
import { modals } from '@mantine/modals';
import { notifications } from '@mantine/notifications';
import { useQuery, useQueryClient } from '@tanstack/react-query';
import {
  IconArrowLeft,
  IconAsterisk,
  IconAt,
  IconBell,
  IconDeviceDesktop,
  IconDeviceMobile,
  IconFingerprint,
  IconInbox,
  IconKey,
  IconLogout,
  IconFilter,
  IconTemplate,
  IconWebhook,
  IconAddressBook,
  IconTransfer,
  IconApi,
  IconPalette,
  IconPlus,
  IconSend,
  IconServer,
  IconCloudDownload,
  IconShieldLock,
  IconTrash,
  IconUserPlus,
} from '@tabler/icons-react';
import { useNavigate, useParams, useSearchParams } from 'react-router';
import { api, oauthStart, type Account, type ConnectedLogin, type Device, type Identity, type PasskeyInfo } from '../lib/api';
import { PROVIDER_NAMES, ProviderIcon } from '../components/OAuth';
import { fromRelative } from '../lib/format';
import { clearOffline, countCached, ensureOfflineUser, getStats, prefetchInbox } from '../lib/offline';
import { currentEndpoint, disablePush } from '../lib/push';
import { friendlyPasskeyError, passkeysSupported, registerPasskey } from '../lib/webauthn';
import { keys, useAccounts, useIdentities, useMe, useOAuthProviders, usePrefs } from '../hooks/data';
import { AccountForm } from '../components/AccountForm';
import { IdentityForm } from '../components/IdentityForm';
import { PushCard, usePushState } from '../components/PushCard';
import { AppFrame, useCurrentAccountId } from '../components/Shell';
import { Circle, Group as RowGroup, ListRow, Sheet, IdentityMark } from '../components/ui';
import { AvatarEditor } from '../components/AvatarEditor';
import { AppearancePage, BG_NAMES } from './Appearance';
import { ApiKeysPage, ContactsPage, DataPage, RulesPage, TemplatesPage, WebhooksPage, useRules, useTemplates, useWebhooks } from './Automation';

function Page({ title, back, action, children }: { title: string; back?: boolean; action?: ReactNode; children: ReactNode }) {
  const navigate = useNavigate();
  return (
    <AppFrame>
      <Box maw={720} mx="auto" px={{ base: 16, md: 32 }} pt={{ base: 12, md: 32 }} pb={32} className="pm-rise">
        <Group justify="space-between" wrap="nowrap" mb={24} mih={44}>
          <Group gap={12} wrap="nowrap">
            {back && (
              <Circle label="Back" onClick={() => navigate('/settings')}>
                <IconArrowLeft size={20} stroke={1.75} />
              </Circle>
            )}
            <Title order={1} fz={back ? 24 : 28} style={{ letterSpacing: '-0.03em' }}>
              {title}
            </Title>
          </Group>
          {action}
        </Group>
        <Stack gap={24}>{children}</Stack>
      </Box>
    </AppFrame>
  );
}

// ------------------------------------------------------------- overview

function Overview() {
  const { data: me } = useMe();
  const { data: accounts = [] } = useAccounts();
  const { data: identities = [] } = useIdentities();
  const { state: pushState } = usePushState();
  const { data: prefs, refetch: refetchPrefs } = usePrefs();
  const navigate = useNavigate();
  const qc = useQueryClient();
  const { colorScheme } = useMantineColorScheme();
  const { data: rules = [] } = useRules();
  const { data: templates = [] } = useTemplates();
  const { data: hooks = [] } = useWebhooks();

  const logout = async () => {
    await api.post('/auth/logout').catch(() => {});
    const { clearOffline } = await import('../lib/offline');
    await clearOffline().catch(() => {});
    qc.clear();
    window.location.replace('/');
  };

  return (
    <Page title="Profile">
      <div className="pm-card-xl" style={{ padding: 24 }}>
        <Group gap={16} wrap="nowrap">
          <AvatarEditor
            compact
            size={64}
            path="/me/avatar"
            version={me?.avatar}
            fallback={me?.name?.slice(0, 1).toUpperCase() || '?'}
            onChange={() => qc.invalidateQueries({ queryKey: ['me'] })}
          />
          <div style={{ minWidth: 0 }}>
            <Text fz={24} fw={700} lh="30px" truncate style={{ letterSpacing: '-0.02em' }}>
              {me?.name}
            </Text>
            <Text fz={13} c="dimmed" truncate>
              {me?.email}
              {me?.is_admin ? ' · Admin' : ''}
            </Text>
          </div>
        </Group>
      </div>

      <RowGroup title="Mail">
        <ListRow icon={<IconInbox size={18} stroke={1.75} />} title="Accounts" subtitle={`${accounts.length} connected`} onClick={() => navigate('/settings/accounts')} />
        <ListRow icon={<IconAt size={18} stroke={1.75} />} title="Addresses" subtitle={`${identities.length} sender identities`} onClick={() => navigate('/settings/identities')} />
        <ListRow
          icon={<IconBell size={18} stroke={1.75} />}
          title="Notifications"
          subtitle={pushState === 'on' ? 'On for this device' : 'Off for this device'}
          onClick={() => navigate('/settings/notifications')}
        />
      </RowGroup>

      <RowGroup title="Automation">
        <ListRow icon={<IconFilter size={18} stroke={1.75} />} title="Rules" subtitle={rules.length ? `${rules.length} rule${rules.length === 1 ? '' : 's'}` : 'Sort new mail automatically'} onClick={() => navigate('/settings/rules')} />
        <ListRow icon={<IconTemplate size={18} stroke={1.75} />} title="Templates" subtitle={templates.length ? `${templates.length} saved` : 'Reusable replies'} onClick={() => navigate('/settings/templates')} />
        <ListRow icon={<IconWebhook size={18} stroke={1.75} />} title="Webhooks" subtitle={hooks.length ? `${hooks.length} connected` : 'Discord or your own service'} onClick={() => navigate('/settings/webhooks')} />
        <ListRow icon={<IconAddressBook size={18} stroke={1.75} />} title="Contacts" onClick={() => navigate('/settings/contacts')} />
        <ListRow icon={<IconTransfer size={18} stroke={1.75} />} title="Import & export" subtitle=".eml and .mbox" onClick={() => navigate('/settings/data')} />
        <ListRow icon={<IconCloudDownload size={18} stroke={1.75} />} title="Offline mail" subtitle="Auto-downloads encrypted Inbox cache" onClick={() => navigate('/settings/offline')} />
        <ListRow icon={<IconApi size={18} stroke={1.75} />} title="API keys" subtitle="For scripts and integrations" onClick={() => navigate('/settings/api')} />
      </RowGroup>

      <RowGroup title="Sending" footer="Time to press Undo after Send. Off sends immediately.">
        <Box p={12}>
          <SegmentedControl
            fullWidth
            value={String(prefs?.undo_seconds ?? 10)}
            onChange={async (v) => {
              await api.put('/prefs', { undo_seconds: Number(v) });
              refetchPrefs();
            }}
            data={[
              { value: '0', label: 'Off' },
              { value: '5', label: '5 s' },
              { value: '10', label: '10 s' },
              { value: '20', label: '20 s' },
              { value: '30', label: '30 s' },
            ]}
          />
        </Box>
      </RowGroup>

      <RowGroup title="Deleting" footer="Ask before moving mail to Trash, or deleting forever from Trash.">
        <Box p={16}>
          <Switch
            size="md"
            label="Confirm before deleting"
            checked={prefs?.confirm_delete ?? true}
            onChange={async (e) => {
              await api.put('/prefs', { confirm_delete: e.currentTarget.checked });
              refetchPrefs();
            }}
          />
        </Box>
      </RowGroup>

      <RowGroup title="Security">
        <ListRow
          icon={<IconFingerprint size={18} stroke={1.75} />}
          title="Passkeys & password"
          subtitle={me?.passkeys ? `${me.passkeys} passkey${me.passkeys === 1 ? '' : 's'}` : 'No passkeys yet'}
          onClick={() => navigate('/settings/security')}
        />
        {me?.is_admin && <ListRow icon={<IconServer size={18} stroke={1.75} />} title="Server" subtitle="Users and registration" onClick={() => navigate('/settings/server')} />}
      </RowGroup>

      <RowGroup title="Appearance">
        <ListRow
          icon={<IconPalette size={18} stroke={1.75} />}
          title="Theme & background"
          subtitle={`${colorScheme === 'auto' ? 'System' : colorScheme === 'dark' ? 'Dark' : 'Light'} · ${prefs?.style === 'simple' ? '' : `${BG_NAMES[prefs?.background ?? 'mesh']} · `}${prefs?.style === 'simple' ? 'Simple' : prefs?.style === 'solid' ? 'Solid' : `Glass ${prefs?.glass_amount ?? 55}`}`}
          onClick={() => navigate('/settings/appearance')}
        />
      </RowGroup>

      <RowGroup>
        <ListRow icon={<IconLogout size={18} stroke={1.75} />} title="Sign out" danger chevron={false} onClick={logout} />
      </RowGroup>
    </Page>
  );
}

// ------------------------------------------------------------- accounts

function AccountsPage() {
  const { data: accounts = [] } = useAccounts();
  const qc = useQueryClient();
  const [editing, setEditing] = useState<Account | 'new' | null>(null);

  const remove = (a: Account) =>
    modals.openConfirmModal({
      title: `Remove ${a.name}?`,
      children: (
        <Text fz={15} c="dimmed">
          PeltyMail forgets this account and its addresses. Your mail stays on the server.
        </Text>
      ),
      labels: { confirm: 'Remove', cancel: 'Cancel' },
      onConfirm: async () => {
        await api.del(`/accounts/${a.id}`);
        setEditing(null);
        qc.invalidateQueries({ queryKey: keys.accounts });
        qc.invalidateQueries({ queryKey: keys.identities });
      },
    });

  return (
    <Page
      title="Accounts"
      back
      action={
        <Circle label="Add account" primary onClick={() => setEditing('new')}>
          <IconPlus size={20} />
        </Circle>
      }
    >
      <RowGroup footer="Usually one catch-all mailbox per server is enough. Add addresses to send as anyone on your domains.">
        {accounts.map((a) => (
          <ListRow
            key={a.id}
            icon={a.auth_type === 'password' ? <IconInbox size={18} stroke={1.75} /> : <ProviderIcon id={a.auth_type} size={18} />}
            title={a.name}
            subtitle={`${a.auth_type === 'password' ? `${a.email} · ${a.imap_host}` : `${PROVIDER_NAMES[a.auth_type]} · ${a.email}`}${a.notify ? '' : ' · muted'}`}
            onClick={() => setEditing(a)}
          />
        ))}
        {accounts.length === 0 && <ListRow icon={<IconPlus size={18} />} title="Connect a mailbox" onClick={() => setEditing('new')} />}
      </RowGroup>
      <Sheet opened={!!editing} onClose={() => setEditing(null)} title={editing === 'new' ? 'Connect mailbox' : 'Edit account'} size="94%">
        {editing && (
          <Stack>
            {editing !== 'new' && editing.auth_type !== 'password' ? (
              <OAuthAccountForm account={editing} onDone={() => setEditing(null)} />
            ) : (
              <AccountForm account={editing === 'new' ? undefined : editing} onDone={() => setEditing(null)} returnTo="/settings/accounts" />
            )}
            {editing !== 'new' && (
              <Button variant="default" leftSection={<IconTrash size={18} />} onClick={() => remove(editing)} fullWidth size="lg">
                Remove account
              </Button>
            )}
          </Stack>
        )}
      </Sheet>
    </Page>
  );
}

function OAuthAccountForm({ account, onDone }: { account: Account; onDone: () => void }) {
  const qc = useQueryClient();
  const [name, setName] = useState(account.name);
  const [notify, setNotify] = useState(account.notify);
  const [saving, setSaving] = useState(false);
  const save = async () => {
    setSaving(true);
    try {
      await api.put(`/accounts/${account.id}`, { ...account, name, notify });
      await qc.invalidateQueries({ queryKey: keys.accounts });
      onDone();
    } catch (e) {
      notifications.show({ message: (e as Error).message });
    } finally {
      setSaving(false);
    }
  };
  return (
    <Stack>
      <RowGroup>
        <ListRow icon={<ProviderIcon id={account.auth_type} size={18} />} title={account.email} subtitle={`Connected with ${PROVIDER_NAMES[account.auth_type]}`} chevron={false} />
      </RowGroup>
      <TextInput label="Display name" value={name} onChange={(e) => setName(e.currentTarget.value)} />
      <Switch label="Push notifications for new mail in this account" checked={notify} onChange={(e) => setNotify(e.currentTarget.checked)} />
      <Button size="lg" fullWidth loading={saving} onClick={save}>
        Save
      </Button>
      <Button variant="default" size="lg" fullWidth leftSection={<ProviderIcon id={account.auth_type} size={18} />} onClick={() => oauthStart(account.auth_type, 'link', '/settings/accounts')}>
        Reconnect {PROVIDER_NAMES[account.auth_type]}
      </Button>
    </Stack>
  );
}

// ------------------------------------------------------------- addresses

function IdentitiesPage() {
  const { data: identities = [] } = useIdentities();
  const { data: accounts = [] } = useAccounts();
  const qc = useQueryClient();
  const [params, setParams] = useSearchParams();
  const [editing, setEditing] = useState<Identity | 'new' | null>(params.get('new') ? 'new' : null);

  const close = () => {
    setEditing(null);
    if (params.get('new')) setParams({}, { replace: true });
  };

  const remove = (i: Identity) =>
    modals.openConfirmModal({
      title: `Remove ${i.email}?`,
      labels: { confirm: 'Remove', cancel: 'Cancel' },
      onConfirm: async () => {
        await api.del(`/identities/${i.id}`);
        close();
        qc.invalidateQueries({ queryKey: keys.identities });
      },
    });

  return (
    <Page
      title="Addresses"
      back
      action={
        <Circle label="Add address" primary onClick={() => setEditing('new')} disabled={accounts.length === 0}>
          <IconPlus size={20} />
        </Circle>
      }
    >
      {accounts.map((a) => {
        const list = identities.filter((i) => i.account_id === a.id);
        return (
          <RowGroup key={a.id} title={`Via ${a.name}`}>
            {list.map((i) => (
              <ListRow
                key={i.id}
                icon={
                  <IdentityMark identity={i} address={i.email.replace('*', 'x')} size={24} />
                }
                title={i.email}
                subtitle={[i.name || 'No sender name', i.wildcard ? 'every address' : null, i.is_default ? 'default' : null].filter(Boolean).join(' · ')}
                onClick={() => setEditing(i)}
              />
            ))}
          </RowGroup>
        );
      })}
      <Text fz={13} c="dimmed" px={4}>
        Use <b>*@yourdomain.com</b> to tag every address of a catch-all domain and reply from the exact address that was written to.
      </Text>
      <Sheet opened={!!editing} onClose={close} title={editing === 'new' ? 'Add address' : 'Edit address'} size="94%">
        {editing && (
          <Stack>
            <IdentityForm identity={editing === 'new' ? undefined : editing} onDone={close} />
            {editing !== 'new' && (
              <Button variant="default" leftSection={<IconTrash size={18} />} onClick={() => remove(editing)} fullWidth size="lg">
                Remove address
              </Button>
            )}
          </Stack>
        )}
      </Sheet>
    </Page>
  );
}

// ---------------------------------------------------------- notifications

function NotificationsPage() {
  const { state, refresh } = usePushState();
  const [endpoint, setEndpoint] = useState<string>();
  useEffect(() => {
    currentEndpoint().then(setEndpoint);
  }, [state]);
  const { data: devices = [], refetch } = useQuery({
    queryKey: ['devices', endpoint],
    queryFn: () => api.get<Device[]>(`/push/devices${endpoint ? `?endpoint=${encodeURIComponent(endpoint)}` : ''}`),
  });
  const [testing, setTesting] = useState(false);

  const test = async () => {
    setTesting(true);
    try {
      const r = await api.post<{ delivered: number }>('/push/test');
      notifications.show({ message: r.delivered ? `Sent to ${r.delivered} device${r.delivered === 1 ? '' : 's'}` : 'No devices registered yet' });
    } finally {
      setTesting(false);
    }
  };

  return (
    <Page title="Notifications" back>
      {state === 'on' ? (
        <RowGroup title="This device">
          <ListRow icon={<IconBell size={18} stroke={1.75} />} title="Push notifications" subtitle="New mail, even when PeltyMail is closed" chevron={false}
            right={
              <Switch
                checked
                onChange={async () => {
                  await disablePush();
                  refresh();
                  refetch();
                }}
                aria-label="Push notifications"
              />
            }
          />
          <ListRow icon={<IconSend size={18} stroke={1.75} />} title={testing ? 'Sending…' : 'Send a test notification'} onClick={test} />
        </RowGroup>
      ) : (
        <PushCard onEnabled={() => { refresh(); refetch(); }} />
      )}
      <RowGroup title="Devices" footer="Every phone, tablet and computer that gets notified.">
        {devices.map((d) => {
          const mobile = /iphone|ipad|android/i.test(d.device_name);
          return (
            <ListRow
              key={d.id}
              icon={mobile ? <IconDeviceMobile size={18} stroke={1.75} /> : <IconDeviceDesktop size={18} stroke={1.75} />}
              title={d.device_name}
              subtitle={`${d.current ? 'This device · ' : ''}added ${fromRelative(Date.parse(d.created_at) / 1000)}`}
              chevron={false}
              right={
                <Circle
                  size={36}
                  label="Remove device"
                  onClick={async () => {
                    await api.del(`/push/devices/${d.id}`);
                    refetch();
                    refresh();
                  }}
                >
                  <IconTrash size={16} stroke={1.75} />
                </Circle>
              }
            />
          );
        })}
        {devices.length === 0 && <ListRow title="No devices yet" subtitle="Open PeltyMail on your phone and computer and turn notifications on." chevron={false} />}
      </RowGroup>
    </Page>
  );
}

// --------------------------------------------------------------- offline

function OfflinePage() {
  const { data: me } = useMe();
  const accounts = useAccounts();
  const accountId = useCurrentAccountId() ?? accounts.data?.[0]?.id;
  const [busy, setBusy] = useState(false);
  const [progress, setProgress] = useState('');
  const [stats, setStats] = useState<{ details: number; lists: number; folders: number; lastPrefetchAt: number | null } | null>(null);

  const refresh = async () => {
    const [c, s] = await Promise.all([countCached(), getStats()]);
    setStats({
      details: c.details,
      lists: c.lists,
      folders: c.folders,
      lastPrefetchAt: s?.lastPrefetchAt ?? null,
    });
  };

  useEffect(() => {
    void refresh();
  }, []);

  const download = async () => {
    if (!accountId) {
      notifications.show({ color: 'red', message: 'Connect an account first' });
      return;
    }
    setBusy(true);
    setProgress('Fetching inbox…');
    try {
      const { messages, bodies } = await prefetchInbox(accountId, 5, (p) => {
        if (p.phase === 'lists') setProgress(`Lists ${Math.min(p.done + 1, p.total)}/${p.total}`);
        else setProgress(`Bodies ${p.done}/${p.total}`);
      });
      notifications.show({
        icon: <IconCloudDownload size={16} />,
        message: `Cached ${bodies} of ${messages} recent messages`,
      });
      await refresh();
    } catch (e) {
      notifications.show({ color: 'red', message: (e as Error).message || 'Download failed' });
    } finally {
      setBusy(false);
      setProgress('');
    }
  };

  const clear = () => {
    modals.openConfirmModal({
      title: 'Clear offline cache?',
      children: <Text size="sm">Removes the encrypted copy of mail on this device. Your mail on the server is unchanged.</Text>,
      labels: { confirm: 'Clear', cancel: 'Cancel' },
      confirmProps: { color: 'red' },
      onConfirm: async () => {
        await clearOffline();
        if (me?.id) await ensureOfflineUser(me.id).catch(() => {});
        setStats({ details: 0, lists: 0, folders: 0, lastPrefetchAt: null });
        notifications.show({ message: 'Offline cache cleared' });
      },
    });
  };

  const subtitle =
    stats == null
      ? 'Checking…'
      : stats.details === 0
        ? 'Nothing cached yet'
        : `${stats.details} message${stats.details === 1 ? '' : 's'} · ${stats.lists} list page${stats.lists === 1 ? '' : 's'}`;

  return (
    <Page title="Offline mail" back>
      <RowGroup
        title="This device"
        footer="PeltyMail auto-downloads ~200 recent Inbox messages per account (encrypted on this device) when you are online, and refreshes after new mail. Sign-out or Clear wipes the cache. Mail on your provider is unchanged."
      >
        <ListRow icon={<IconCloudDownload size={18} stroke={1.75} />} title="Cached mail" subtitle={subtitle} chevron={false} />
        {stats?.lastPrefetchAt ? (
          <ListRow title="Last download" subtitle={fromRelative(Math.floor(stats.lastPrefetchAt / 1000))} chevron={false} />
        ) : null}
      </RowGroup>

      <Stack gap={12}>
        <Button size="lg" fullWidth leftSection={<IconCloudDownload size={18} />} loading={busy} onClick={download} disabled={!accountId}>
          {busy ? progress || 'Downloading…' : 'Download now'}
        </Button>
        <Button size="lg" fullWidth variant="default" color="red" leftSection={<IconTrash size={18} />} onClick={clear} disabled={busy || !stats?.details}>
          Clear offline cache
        </Button>
      </Stack>
    </Page>
  );
}

// --------------------------------------------------------------- security

function SecurityPage() {
  const { data: me } = useMe();
  const qc = useQueryClient();
  const { data: passkeys = [], refetch } = useQuery({ queryKey: ['passkeys'], queryFn: () => api.get<PasskeyInfo[]>('/passkeys') });
  const [adding, setAdding] = useState(false);
  const [name, setName] = useState(me?.name ?? '');
  const [pw, setPw] = useState({ current: '', next: '' });
  const [pwOpen, setPwOpen] = useState(false);

  const addPasskey = async () => {
    setAdding(true);
    try {
      await registerPasskey();
      notifications.show({ icon: <IconFingerprint size={16} />, message: 'Passkey added' });
      refetch();
      qc.invalidateQueries({ queryKey: keys.me });
    } catch (e) {
      notifications.show({ title: 'Passkey not added', message: friendlyPasskeyError(e) });
    } finally {
      setAdding(false);
    }
  };

  const save = async (body: object, msg: string) => {
    try {
      qc.setQueryData(keys.me, await api.put('/auth/me', body));
      notifications.show({ message: msg });
      setPw({ current: '', next: '' });
      setPwOpen(false);
    } catch (e) {
      notifications.show({ message: (e as Error).message });
    }
  };

  return (
    <Page title="Passkeys & password" back>
      <RowGroup title="Passkeys" footer="Sign in with Face ID, Touch ID, Windows Hello or your phone. Nothing to type, nothing to phish.">
        {passkeys.map((p) => (
          <ListRow
            key={p.id}
            icon={<IconFingerprint size={18} stroke={1.75} />}
            title={p.name}
            subtitle={`added ${fromRelative(Date.parse(p.created_at) / 1000)}${p.last_used_at ? ` · used ${fromRelative(Date.parse(p.last_used_at) / 1000)}` : ''}`}
            chevron={false}
            right={
              <Circle
                size={36}
                label="Remove passkey"
                onClick={() =>
                  modals.openConfirmModal({
                    title: `Remove “${p.name}”?`,
                    labels: { confirm: 'Remove', cancel: 'Cancel' },
                    onConfirm: async () => {
                      try {
                        await api.del(`/passkeys/${p.id}`);
                        refetch();
                      } catch (e) {
                        notifications.show({ message: (e as Error).message });
                      }
                    },
                  })
                }
              >
                <IconTrash size={16} stroke={1.75} />
              </Circle>
            }
          />
        ))}
        {passkeysSupported() ? (
          <ListRow icon={<IconPlus size={18} />} title={adding ? 'Waiting for your device…' : 'Add a passkey'} chevron={false} onClick={adding ? undefined : addPasskey} />
        ) : (
          <ListRow title="This browser does not support passkeys" chevron={false} />
        )}
      </RowGroup>

      <ConnectedLogins />

      <RowGroup title="Profile">
        <Group p={12} gap={8} wrap="nowrap" align="flex-end">
          <TextInput label="Name" value={name} onChange={(e) => setName(e.currentTarget.value)} style={{ flex: 1 }} />
          <Button variant="default" onClick={() => save({ name }, 'Saved')}>
            Save
          </Button>
        </Group>
      </RowGroup>

      <RowGroup title="Password" footer="Changing your password signs out your other devices.">
        <ListRow icon={<IconKey size={18} stroke={1.75} />} title={me?.has_password ? 'Change password' : 'Set a password'} onClick={() => setPwOpen(true)} />
      </RowGroup>

      <Sheet opened={pwOpen} onClose={() => setPwOpen(false)} title="Password">
        <Stack>
          {me?.has_password && (
            <PasswordInput label="Current password" value={pw.current} onChange={(e) => setPw({ ...pw, current: e.currentTarget.value })} autoComplete="current-password" />
          )}
          <PasswordInput label="New password" description="At least 8 characters" value={pw.next} onChange={(e) => setPw({ ...pw, next: e.currentTarget.value })} autoComplete="new-password" />
          <Button size="lg" fullWidth disabled={pw.next.length < 8} onClick={() => save({ current_password: pw.current, new_password: pw.next }, 'Password changed')}>
            Save password
          </Button>
        </Stack>
      </Sheet>
    </Page>
  );
}

function ConnectedLogins() {
  const { data: providers } = useOAuthProviders();
  const { data: logins = [], refetch } = useQuery({ queryKey: ['logins'], queryFn: () => api.get<ConnectedLogin[]>('/auth/logins') });
  if (!providers?.login.length && logins.length === 0) return null;
  const nameOf = (id: string) => providers?.login.find((p) => p.id === id)?.name ?? PROVIDER_NAMES[id] ?? id;
  return (
    <RowGroup title="Sign-in with" footer="Use these to sign in to PeltyMail. They don't connect a mailbox.">
      {logins.map((l) => (
        <ListRow
          key={l.id}
          icon={<ProviderIcon id={l.provider} size={18} />}
          title={nameOf(l.provider)}
          subtitle={l.email ?? undefined}
          chevron={false}
          right={
            <Circle
              size={36}
              label={`Disconnect ${nameOf(l.provider)}`}
              onClick={() =>
                modals.openConfirmModal({
                  title: `Disconnect ${nameOf(l.provider)}?`,
                  children: (
                    <Text fz={15} c="dimmed">
                      You won't be able to sign in with it anymore.
                    </Text>
                  ),
                  labels: { confirm: 'Disconnect', cancel: 'Cancel' },
                  onConfirm: async () => {
                    try {
                      await api.del(`/auth/logins/${l.id}`);
                      refetch();
                    } catch (e) {
                      notifications.show({ message: (e as Error).message });
                    }
                  },
                })
              }
            >
              <IconTrash size={16} stroke={1.75} />
            </Circle>
          }
        />
      ))}
      {providers?.login
        .filter((p) => !logins.some((l) => l.provider === p.id))
        .map((p) => (
          <ListRow key={p.id} icon={<ProviderIcon id={p.id} size={18} />} title={`Connect ${p.name}`} onClick={() => oauthStart(p.id, 'connect', '/settings/security')} />
        ))}
    </RowGroup>
  );
}

// ----------------------------------------------------------------- server

function ServerPage() {
  const { data: settings, refetch } = useQuery({ queryKey: ['admin-settings'], queryFn: () => api.get<{ allow_registration: boolean }>('/admin/settings') });
  const { data: users = [], refetch: refetchUsers } = useQuery({
    queryKey: ['admin-users'],
    queryFn: () => api.get<{ id: number; email: string; name: string; is_admin: boolean; created_at: string }[]>('/admin/users'),
  });
  const { data: me } = useMe();
  const [inviting, setInviting] = useState(false);
  const [nu, setNu] = useState({ name: '', email: '', password: '' });

  return (
    <Page
      title="Server"
      back
      action={
        <Circle label="Add user" primary onClick={() => setInviting(true)}>
          <IconUserPlus size={20} />
        </Circle>
      }
    >
      <RowGroup>
        <ListRow
          icon={<IconShieldLock size={18} stroke={1.75} />}
          title="Open registration"
          subtitle="Anyone who can reach this server can sign up"
          chevron={false}
          right={
            <Switch
              checked={!!settings?.allow_registration}
              onChange={async (e) => {
                await api.put('/admin/settings', { allow_registration: e.currentTarget.checked });
                refetch();
              }}
              aria-label="Open registration"
            />
          }
        />
      </RowGroup>
      <RowGroup title="Users">
        {users.map((u) => (
          <ListRow
            key={u.id}
            icon={<span style={{ fontSize: 13, fontWeight: 600 }}>{u.name.slice(0, 1).toUpperCase()}</span>}
            title={u.name}
            subtitle={`${u.email}${u.is_admin ? ' · admin' : ''}`}
            chevron={false}
            right={
              u.id !== me?.id ? (
                <Circle
                  size={36}
                  label="Delete user"
                  onClick={() =>
                    modals.openConfirmModal({
                      title: `Delete ${u.email}?`,
                      labels: { confirm: 'Delete', cancel: 'Cancel' },
                      onConfirm: async () => {
                        await api.del(`/admin/users/${u.id}`);
                        refetchUsers();
                      },
                    })
                  }
                >
                  <IconTrash size={16} stroke={1.75} />
                </Circle>
              ) : undefined
            }
          />
        ))}
      </RowGroup>
      <Sheet opened={inviting} onClose={() => setInviting(false)} title="Add user">
        <Stack>
          <TextInput label="Name" value={nu.name} onChange={(e) => setNu({ ...nu, name: e.currentTarget.value })} />
          <TextInput label="Email" value={nu.email} onChange={(e) => setNu({ ...nu, email: e.currentTarget.value })} />
          <PasswordInput label="Password" value={nu.password} onChange={(e) => setNu({ ...nu, password: e.currentTarget.value })} />
          <Button
            size="lg"
            fullWidth
            onClick={async () => {
              try {
                await api.post('/admin/users', nu);
                setNu({ name: '', email: '', password: '' });
                setInviting(false);
                refetchUsers();
              } catch (e) {
                notifications.show({ message: (e as Error).message });
              }
            }}
          >
            Create user
          </Button>
        </Stack>
      </Sheet>
    </Page>
  );
}

export function SettingsPage() {
  const { tab } = useParams();
  const { data: me } = useMe();
  switch (tab) {
    case 'accounts':
      return <AccountsPage />;
    case 'identities':
      return <IdentitiesPage />;
    case 'notifications':
      return <NotificationsPage />;
    case 'security':
      return <SecurityPage />;
    case 'rules':
      return <RulesPage Page={Page} />;
    case 'templates':
      return <TemplatesPage Page={Page} />;
    case 'webhooks':
      return <WebhooksPage Page={Page} />;
    case 'api':
      return <ApiKeysPage Page={Page} />;
    case 'data':
      return <DataPage Page={Page} />;
    case 'offline':
      return <OfflinePage />;
    case 'contacts':
      return <ContactsPage Page={Page} />;
    case 'appearance':
      return <AppearancePage Page={Page} />;
    case 'server':
      return me?.is_admin ? <ServerPage /> : <Overview />;
    default:
      return <Overview />;
  }
}

// --------------------------------------------------------------- addresses tab

export function AddressesPage() {
  const { data: identities = [] } = useIdentities();
  const { data: accounts = [] } = useAccounts();
  const navigate = useNavigate();
  return (
    <AppFrame>
      <Box maw={720} mx="auto" px={{ base: 16, md: 32 }} pt={{ base: 12, md: 32 }} pb={32} className="pm-rise">
        <Group justify="space-between" mb={8} mih={44}>
          <Title order={1} fz={28} style={{ letterSpacing: '-0.03em' }}>
            Addresses
          </Title>
          <Circle label="Add address" primary onClick={() => navigate('/settings/identities?new=1')}>
            <IconPlus size={20} />
          </Circle>
        </Group>
        <Text fz={15} c="dimmed" mb={24}>
          Every address on your domains. Tap one to see only the mail sent to it.
        </Text>
        <Stack gap={24}>
          {accounts.map((a) => (
            <RowGroup key={a.id} title={a.name}>
              {identities
                .filter((i) => i.account_id === a.id)
                .map((i) => (
                  <ListRow
                    key={i.id}
                    icon={
                      i.wildcard ? (
                        <IconAsterisk size={16} stroke={2} />
                      ) : (
                        <IdentityMark identity={i} address={i.email} size={24} />
                      )
                    }
                    title={i.email}
                    subtitle={i.name || undefined}
                    onClick={() => navigate(`/mail/${a.id}/INBOX?to=${encodeURIComponent(i.email)}`)}
                  />
                ))}
            </RowGroup>
          ))}
        </Stack>
      </Box>
    </AppFrame>
  );
}
