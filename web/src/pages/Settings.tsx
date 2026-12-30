import { useEffect, useState, type ReactNode } from 'react';
import { ActionIcon, Box, Button, Group, PasswordInput, SegmentedControl, Select, Stack, Switch, Text, TextInput, Title, useMantineColorScheme } from '@mantine/core';
import { modals } from '@mantine/modals';
import { notifications } from '@mantine/notifications';
import { useQuery, useQueryClient } from '@tanstack/react-query';
import {
  IconArrowDown,
  IconArrowLeft,
  IconArrowUp,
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
  IconTrash,
  IconSearch,
  IconSettings,
  IconLock,
  IconRobot,
  IconTag,
  IconBeach,
  type Icon,
} from '@tabler/icons-react';
import { Navigate, useNavigate, useParams, useSearchParams } from 'react-router';
import { api, oauthStart, type Account, type AuthSession, type ConnectedLogin, type Device, type Identity, type Me, type PasskeyInfo } from '../lib/api';
import QRCode from 'qrcode';
import { PROVIDER_NAMES, ProviderIcon } from '../components/OAuth';
import { fromRelative } from '../lib/format';
import {
  clearOffline,
  countCached,
  ensureOfflineUser,
  formatOfflineLimit,
  getOfflineDownloadLimit,
  getStats,
  OFFLINE_LIMIT_OPTIONS,
  prefetchInbox,
  setOfflineDownloadLimit,
  type OfflineDownloadLimit,
} from '../lib/offline';
import { currentEndpoint, disablePush } from '../lib/push';
import { disconnectServer, isDesktopApp, isLocalApp } from '../lib/desktop';
import { InboxSettings } from '../components/InboxSettings';
import { DesktopSettings } from '../components/DesktopSettings';
import { friendlyPasskeyError, passkeysSupported, registerPasskey } from '../lib/webauthn';
import { keys, useAccounts, useIdentities, useMe, useOAuthProviders, usePrefs } from '../hooks/data';
import { OabSync } from '../components/OabSync';
import { AccountForm, CatchAllSwitch } from '../components/AccountForm';
import { IdentityForm } from '../components/IdentityForm';
import { PushCard, usePushState } from '../components/PushCard';
import { AppFrame, useCurrentAccountId, useIsDesktop } from '../components/Shell';
import { Circle, Group as RowGroup, ListRow, Sheet, IdentityMark } from '../components/ui';
import { AvatarEditor } from '../components/AvatarEditor';
import { useAppName } from '../lib/brand';
import { AppearancePage } from './Appearance';
import { useRules, useTemplates, useWebhooks } from '../hooks/automation';
import { ApiKeysPage, DataPage, RulesPage, TemplatesPage, WebhooksPage } from './Automation';
import { AiSettingsPage } from './AiSettings';
import { SuiteEncryptionPage, SuiteLabelsPage, SuiteVacationPage } from './SuiteSettings';

interface NavItem {
  /** URL segment after /settings ('' = General) */
  key: string;
  title: string;
  tint: string;
  icon: Icon;
  group: string;
  admin?: boolean;
  /** extra words the search should match */
  terms?: string;
}

const NAV: NavItem[] = [
  { key: '', title: 'General', tint: '#8e8e93', icon: IconSettings, group: 'You', terms: 'undo send delete confirm profile avatar' },
  { key: 'appearance', title: 'Appearance', tint: '#bf5af2', icon: IconPalette, group: 'You', terms: 'theme dark light floating accent color style' },
  { key: 'notifications', title: 'Notifications', tint: '#ff9f0a', icon: IconBell, group: 'You', terms: 'push devices' },
  { key: 'computer', title: 'This computer', tint: '#0a84ff', icon: IconDeviceDesktop, group: 'You', terms: 'pin lock startup login autostart background tray sound desktop' },
  { key: 'security', title: 'Security', tint: '#30d158', icon: IconFingerprint, group: 'You', terms: 'security login sign in 2fa totp passkey session device' },
  { key: 'encryption', title: 'Encryption', tint: '#64d2ff', icon: IconLock, group: 'You', terms: 'pgp openpgp smime s/mime certificate sign encrypt key' },
  { key: 'ai', title: 'Assistant & spelling', tint: '#bf5af2', icon: IconRobot, group: 'You', terms: 'ai assistant chat summarize summary write reply spelling spell check dictionary language openai anthropic claude ollama key model' },
  { key: 'accounts', title: 'Accounts', tint: '#0a84ff', icon: IconInbox, group: 'Mail', terms: 'mailbox imap gmail connect' },
  { key: 'identities', title: 'Addresses', tint: '#32ade6', icon: IconAt, group: 'Mail', terms: 'identities alias catch-all signature' },
  { key: 'vacation', title: 'Vacation', tint: '#ff9f0a', icon: IconBeach, group: 'Mail', terms: 'out of office auto reply' },
  { key: 'labels', title: 'Labels & search', tint: '#ff375f', icon: IconTag, group: 'Mail', terms: 'labels keywords saved search' },
  { key: 'offline', title: 'Offline mail', tint: '#5ac8fa', icon: IconCloudDownload, group: 'Mail', terms: 'cache download limit all inbox' },
  { key: 'rules', title: 'Rules', tint: '#af52de', icon: IconFilter, group: 'Automation', terms: 'filters sort' },
  { key: 'templates', title: 'Templates', tint: '#34c759', icon: IconTemplate, group: 'Automation', terms: 'replies' },
  { key: 'webhooks', title: 'Webhooks', tint: '#5e5ce6', icon: IconWebhook, group: 'Automation', terms: 'discord' },
  { key: 'contacts', title: 'Contacts', tint: '#ac8e68', icon: IconAddressBook, group: 'Automation', terms: 'people' },
  { key: 'data', title: 'Import & export', tint: '#636366', icon: IconTransfer, group: 'Automation', terms: 'eml mbox backup' },
  { key: 'api', title: 'API keys', tint: '#ff453a', icon: IconApi, group: 'Automation', terms: 'rest mcp cursor token' },
  { key: 'admin', title: 'Admin', tint: '#8e8e93', icon: IconServer, group: 'Admin', admin: true, terms: 'users registration server people updates version nightly restart' },
];

/** macOS System Settings-style section list (desktop). */
function SettingsNav() {
  const { tab = '' } = useParams();
  const navigate = useNavigate();
  const { data: me } = useMe();
  const [q, setQ] = useState('');
  const needle = q.trim().toLowerCase();
  const items = NAV.filter((n) => (!n.admin || me?.is_admin) && (n.key !== 'security' || !isLocalApp) && (n.key !== 'computer' || isDesktopApp) && (!needle || `${n.title} ${n.terms ?? ''}`.toLowerCase().includes(needle)));
  const groups = [...new Set(items.map((n) => n.group))];
  const go = (key: string) => {
    if (key === 'admin') {
      navigate('/admin');
      return;
    }
    if (key === 'contacts') {
      navigate('/contacts');
      return;
    }
    navigate(`/settings${key ? `/${key}` : ''}`);
  };

  return (
    <nav className="pm-prefs-nav" aria-label="Settings sections">
      <TextInput
        className="pm-prefs-search"
        size="sm"
        placeholder="Search"
        leftSection={<IconSearch size={15} stroke={1.75} />}
        value={q}
        onChange={(e) => setQ(e.currentTarget.value)}
        onKeyDown={(e) => {
          if (e.key === 'Enter' && items[0]) go(items[0].key);
          if (e.key === 'Escape') setQ('');
        }}
        aria-label="Search settings"
      />
      <button type="button" className="pm-prefs-me" onClick={() => go('')}>
        <span className="pm-prefs-me-avatar">
          {me?.avatar ? <img src={`/api/me/avatar?v=${me.avatar}`} alt="" /> : (me?.name?.slice(0, 1).toUpperCase() ?? '?')}
        </span>
        <span className="pm-prefs-me-text">
          <span className="pm-prefs-me-name">{me?.name}</span>
          <span className="pm-prefs-me-mail">{me?.email}</span>
        </span>
      </button>
      {groups.map((g) => (
        <div key={g} className="pm-prefs-group">
          <div className="pm-prefs-group-title">{g}</div>
          {items
            .filter((n) => n.group === g)
            .map((n) => {
              const I = n.icon;
              return (
                <button
                  key={n.key}
                  type="button"
                  className="pm-prefs-item"
                  data-active={tab === n.key || undefined}
                  aria-current={tab === n.key ? 'page' : undefined}
                  onClick={() => go(n.key)}
                >
                  <span className="pm-prefs-icon" style={{ background: n.tint }}>
                    <I size={14} stroke={2} color="#fff" />
                  </span>
                  {n.title}
                </button>
              );
            })}
        </div>
      ))}
      {items.length === 0 && <div className="pm-prefs-none">No settings match this search</div>}
    </nav>
  );
}

function Page({ title, back, action, children }: { title: string; back?: boolean; action?: ReactNode; children: ReactNode }) {
  const navigate = useNavigate();
  const desktop = useIsDesktop();
  if (desktop) {
    return (
      <AppFrame>
        <div className="pm-prefs">
          <SettingsNav />
          <div className="pm-prefs-content pm-scroll">
            <div className="pm-settings-page pm-prefs-page" key={title}>
              <header className="pm-prefs-head">
                <h1 className="pm-prefs-title">{title}</h1>
                {action ? <div className="pm-settings-head-action">{action}</div> : null}
              </header>
              <div className="pm-settings-stack">{children}</div>
            </div>
          </div>
        </div>
      </AppFrame>
    );
  }
  return (
    <AppFrame>
      <div className="pm-settings-page pm-rise">
        <header className={`pm-settings-head${back ? ' pm-settings-head-back' : ''}`}>
          {back ? (
            <div className="pm-settings-head-row">
              <button type="button" className="pm-settings-back" onClick={() => navigate('/settings')} aria-label="Back">
                <IconArrowLeft size={20} stroke={1.75} />
                <span>Settings</span>
              </button>
              <div className="pm-settings-head-action">{action}</div>
            </div>
          ) : null}
          <h1 className={back ? 'pm-settings-title pm-settings-title-sub' : 'pm-settings-title pm-settings-title-large'}>{title}</h1>
          {!back && action ? <div className="pm-settings-head-action pm-settings-head-action-root">{action}</div> : null}
        </header>
        <div className="pm-settings-stack">{children}</div>
      </div>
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
  const desktop = useIsDesktop();
  const [name, setName] = useState(me?.name ?? '');
  const [savingName, setSavingName] = useState(false);

  useEffect(() => {
    setName(me?.name ?? '');
  }, [me?.name]);

  const saveName = async () => {
    const next = name.trim();
    if (!next || next === me?.name) return;
    setSavingName(true);
    try {
      qc.setQueryData(keys.me, await api.put('/auth/me', { name: next }));
      notifications.show({ message: 'Name saved' });
    } catch (e) {
      notifications.show({ message: (e as Error).message });
    } finally {
      setSavingName(false);
    }
  };

  const logout = async () => {
    if (!(await import('../lib/notes').then((n) => n.safeToClear()))) return;
    if (isDesktopApp) return disconnectServer().catch((e: Error) => notifications.show({ message: e.message }));
    await api.post('/auth/logout').catch(() => {});
    const { clearOffline } = await import('../lib/offline');
    await clearOffline().catch(() => {});
    qc.clear();
    window.location.replace('/');
  };

  const nameDirty = name.trim().length > 0 && name.trim() !== (me?.name ?? '');

  return (
    <Page title={desktop ? 'General' : 'Settings'}>
      <div className="pm-settings-profile">
        <AvatarEditor
          compact
          size={72}
          path="/me/avatar"
          version={me?.avatar}
          fallback={me?.name?.slice(0, 1).toUpperCase() || '?'}
          onChange={() => qc.invalidateQueries({ queryKey: ['me'] })}
        />
        <div className="pm-settings-profile-name-row">
          <input
            className="pm-settings-profile-name-input"
            aria-label="Display name"
            value={name}
            maxLength={128}
            spellCheck={false}
            onChange={(e) => setName(e.currentTarget.value)}
            onKeyDown={(e) => {
              if (e.key === 'Enter') {
                e.preventDefault();
                void saveName();
              }
              if (e.key === 'Escape') setName(me?.name ?? '');
            }}
            onBlur={() => {
              if (nameDirty) void saveName();
              else if (!name.trim()) setName(me?.name ?? '');
            }}
          />
          {nameDirty ? (
            <button type="button" className="pm-settings-profile-save" disabled={savingName} onMouseDown={(e) => e.preventDefault()} onClick={() => void saveName()}>
              {savingName ? 'Saving…' : 'Save'}
            </button>
          ) : null}
        </div>
        <Text className="pm-settings-profile-mail" truncate>
          {isLocalApp ? 'On this computer' : me?.email}
          {me?.is_admin ? ' · Admin' : ''}
        </Text>
      </div>

      {!desktop && (<>
      <RowGroup title="Mail">
        <ListRow tint="#0a84ff" icon={<IconInbox size={17} stroke={1.75} color="#fff" />} title="Accounts" subtitle={`${accounts.length} connected`} onClick={() => navigate('/settings/accounts')} />
        <ListRow tint="#64d2ff" icon={<IconAt size={17} stroke={1.75} color="#fff" />} title="Addresses" subtitle={`${identities.length} sender identities`} onClick={() => navigate('/settings/identities')} />
        <ListRow
          tint="#ff9f0a"
          icon={<IconBell size={17} stroke={1.75} color="#fff" />}
          title="Notifications"
          subtitle={pushState === 'on' ? 'On for this device' : 'Off for this device'}
          onClick={() => navigate('/settings/notifications')}
        />
      </RowGroup>

      <RowGroup title="Automation">
        <ListRow tint="#bf5af2" icon={<IconFilter size={17} stroke={1.75} color="#fff" />} title="Rules" subtitle={rules.length ? `${rules.length} rule${rules.length === 1 ? '' : 's'}` : 'Sort new mail automatically'} onClick={() => navigate('/settings/rules')} />
        <ListRow tint="#30d158" icon={<IconTemplate size={17} stroke={1.75} color="#fff" />} title="Templates" subtitle={templates.length ? `${templates.length} saved` : 'Reusable replies'} onClick={() => navigate('/settings/templates')} />
        <ListRow tint="#5e5ce6" icon={<IconWebhook size={17} stroke={1.75} color="#fff" />} title="Webhooks" subtitle={hooks.length ? `${hooks.length} connected` : 'Discord or your own service'} onClick={() => navigate('/settings/webhooks')} />
        <ListRow tint="#ac8e68" icon={<IconAddressBook size={17} stroke={1.75} color="#fff" />} title="Contacts" onClick={() => navigate('/settings/contacts')} />
        <ListRow tint="#636366" icon={<IconTransfer size={17} stroke={1.75} color="#fff" />} title="Import & export" subtitle=".eml and .mbox" onClick={() => navigate('/settings/data')} />
        <ListRow tint="#64d2ff" icon={<IconCloudDownload size={17} stroke={1.75} color="#fff" />} title="Offline mail" subtitle="Encrypted Inbox cache on this device" onClick={() => navigate('/settings/offline')} />
        <ListRow tint="#ff453a" icon={<IconApi size={17} stroke={1.75} color="#fff" />} title="API keys" subtitle="ChatGPT, Cursor, REST" onClick={() => navigate('/settings/api')} />
      </RowGroup>
      </>)}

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
        <Box className="pm-settings-switch">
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

      <InboxSettings />

      <RowGroup title="Tracking" footer="Many mails carry a hidden image that reports when you open them, and links that name you. Both are handled on this device. Hidden images stay blocked when you show the other images of a mail.">
        <Box className="pm-settings-switch">
          {([['block_trackers', 'Block trackers'], ['clean_links', 'Clean links']] as const).map(([name, label]) => (
            <Switch
              key={name}
              size="md"
              label={label}
              mb={name === 'block_trackers' ? 'sm' : 0}
              checked={prefs?.[name] !== false}
              onChange={async (e) => {
                await api.put('/prefs', { [name]: e.currentTarget.checked });
                refetchPrefs();
              }}
            />
          ))}
        </Box>
      </RowGroup>

      <RowGroup title="Read receipts" footer="Opt-in only. Adds a Disposition-Notification-To header when you send. Recipients can still ignore it.">
        <Box className="pm-settings-switch">
          <Switch
            size="md"
            label="Request a read receipt when sending"
            checked={!!prefs?.request_read_receipt}
            onChange={async (e) => {
              await api.put('/prefs', { request_read_receipt: e.currentTarget.checked });
              refetchPrefs();
            }}
          />
        </Box>
      </RowGroup>

      {!desktop && (<>
      {!isLocalApp && <RowGroup title="Security">
        <ListRow
          tint="#30d158"
          icon={<IconFingerprint size={17} stroke={1.75} color="#fff" />}
          title="Security"
          subtitle={
            me?.requires_2fa_setup
              ? 'Set up 2FA to continue'
              : me?.totp_enabled
                ? '2FA on'
                : me?.passkeys
                  ? `${me.passkeys} passkey${me.passkeys === 1 ? '' : 's'}`
                  : 'Passkeys, 2FA, devices'
          }
          onClick={() => navigate('/settings/security')}
        />
        {me?.is_admin && (
          <ListRow tint="#8e8e93" icon={<IconServer size={17} stroke={1.75} color="#fff" />} title="Admin" subtitle="People and registration" onClick={() => navigate('/admin')} />
        )}
      </RowGroup>}

      <RowGroup title="Appearance">
        <ListRow
          tint="#bf5af2"
          icon={<IconPalette size={17} stroke={1.75} color="#fff" />}
          title="Appearance"
          subtitle={`${prefs?.style === 'float' ? 'Floating' : 'Mail'} · ${colorScheme === 'auto' ? 'System' : colorScheme === 'dark' ? 'Dark' : 'Light'} · ${(prefs?.accent ?? 'blue').replace(/^./, (c) => c.toUpperCase())}`}
          onClick={() => navigate('/settings/appearance')}
        />
      </RowGroup>
      </>)}

      {!isLocalApp && (
        <RowGroup>
          <ListRow tint="#ff453a" icon={<IconLogout size={17} stroke={1.75} color="#fff" />} title="Sign out" danger chevron={false} onClick={logout} />
        </RowGroup>
      )}
    </Page>
  );
}

// ------------------------------------------------------------- accounts

function AccountsPage() {
  const { data: me } = useMe();
  const appName = useAppName();
  const { data: accounts = [] } = useAccounts();
  const qc = useQueryClient();
  const [params, setParams] = useSearchParams();
  const editId = Number(params.get('edit') || 0) || null;
  const [editing, setEditing] = useState<Account | 'new' | null>(null);

  useEffect(() => {
    if (!editId || !accounts.length) return;
    const match = accounts.find((a) => a.id === editId);
    if (match) setEditing(match);
  }, [editId, accounts]);

  const closeEdit = () => {
    setEditing(null);
    if (params.get('edit')) setParams({}, { replace: true });
  };

  const remove = (a: Account) =>
    modals.openConfirmModal({
      title: `Remove ${a.name}?`,
      children: (
        <Text fz={15} c="dimmed">
          {appName} forgets this account and its addresses. Your mail stays on the server.
        </Text>
      ),
      labels: { confirm: 'Remove', cancel: 'Cancel' },
      onConfirm: async () => {
        await api.del(`/accounts/${a.id}`);
        closeEdit();
        qc.invalidateQueries({ queryKey: keys.accounts });
        qc.invalidateQueries({ queryKey: keys.identities });
      },
    });

  const move = async (index: number, delta: number) => {
    const next = index + delta;
    if (next < 0 || next >= accounts.length) return;
    const ids = accounts.map((a) => a.id);
    [ids[index], ids[next]] = [ids[next], ids[index]];
    await api.put('/accounts/order', { ids });
    qc.invalidateQueries({ queryKey: keys.accounts });
  };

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
      <RowGroup footer="Use the arrows to set sidebar order. Flip Catch-all on an account, or add addresses to send as anyone on your domains.">
        {accounts.map((a, i) => (
          <ListRow
            key={a.id}
            icon={a.auth_type === 'password' ? <IconInbox size={18} stroke={1.75} /> : <ProviderIcon id={a.auth_type} size={18} />}
            title={a.name}
            subtitle={`${a.auth_type === 'password' ? `${a.email} · ${a.imap_host}` : `${PROVIDER_NAMES[a.auth_type]} · ${a.email}`}${a.notify ? '' : ' · muted'}`}
            onClick={() => setEditing(a)}
            chevron={false}
            right={
              accounts.length > 1 ? (
                <Group gap={2} wrap="nowrap" onClick={(e) => e.stopPropagation()}>
                  <ActionIcon variant="subtle" color="gray" disabled={i === 0} onClick={() => move(i, -1)} aria-label="Move up">
                    <IconArrowUp size={16} />
                  </ActionIcon>
                  <ActionIcon variant="subtle" color="gray" disabled={i === accounts.length - 1} onClick={() => move(i, 1)} aria-label="Move down">
                    <IconArrowDown size={16} />
                  </ActionIcon>
                </Group>
              ) : undefined
            }
          />
        ))}
        {accounts.length === 0 && <ListRow icon={<IconPlus size={18} />} title="Connect a mailbox" onClick={() => setEditing('new')} />}
      </RowGroup>
      <Sheet opened={!!editing} onClose={closeEdit} title={editing === 'new' ? 'Connect mailbox' : 'Edit account'} size="94%">
        {editing && (
          <Stack>
            {editing !== 'new' && editing.auth_type !== 'password' ? (
              <OAuthAccountForm account={editing} onDone={closeEdit} />
            ) : (
              <AccountForm account={editing === 'new' ? undefined : editing} onDone={closeEdit} returnTo="/settings/accounts" />
            )}
            {me && editing !== 'new' && editing.auth_type === 'ews' && !editing.shared && editing.smtp_host && (
              <OabSync key={`${me.id}:${editing.id}`} userId={me.id} accountId={editing.id} />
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
      <TextInput
        label="Title in sidebar"
        description="Shown above this mailbox’s folders."
        value={name}
        onChange={(e) => setName(e.currentTarget.value)}
      />
      <CatchAllSwitch account={account} />
      <Switch label="Push notifications for new mail in this account" checked={notify} onChange={(e) => setNotify(e.currentTarget.checked)} />
      <Button size="lg" fullWidth loading={saving} onClick={save}>
        Save
      </Button>
      {account.auth_type !== 'ews' && <Button variant="default" size="lg" fullWidth leftSection={<ProviderIcon id={account.auth_type} size={18} />} onClick={() => oauthStart(account.auth_type, 'link', '/settings/accounts')}>
        Reconnect {PROVIDER_NAMES[account.auth_type]}
      </Button>}
      {(account.auth_type === 'google' || account.auth_type === 'microsoft') && (
        <Text fz={12} c="dimmed">
          Reconnect after calendar/contacts upgrades so PeltyMail can push edits, not only pull.
        </Text>
      )}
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
                  <IdentityMark identity={i} address={i.email.replaceAll('*', 'x')} size={24} />
                }
                title={i.email}
                subtitle={[i.name || 'No sender name', i.wildcard ? 'every address' : null, i.can_send === false ? 'receive only' : null, i.is_default ? 'default' : null, i.can_send === false ? null : i.signature ? 'has signature' : 'no signature'].filter(Boolean).join(' · ')}
                onClick={() => setEditing(i)}
              />
            ))}
          </RowGroup>
        );
      })}
      <Text fz={13} c="dimmed" px={4}>
        Use <b>*@yourdomain.com</b> for catch-all: tag every address and reply as that address. New mail still sends from your main address.
      </Text>
      <Sheet opened={!!editing} onClose={close} title={editing === 'new' ? 'Add address' : 'Edit address & signature'} size="94%">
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
  const appName = useAppName();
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
      notifications.show({ message: isDesktopApp ? (r.delivered ? 'Sent. Nothing appeared? Allow PeltyMail in your system’s notification settings.' : 'Notifications are off') : r.delivered ? `Sent to ${r.delivered} device${r.delivered === 1 ? '' : 's'}` : 'No devices registered yet' });
    } finally {
      setTesting(false);
    }
  };

  return (
    <Page title="Notifications" back>
      {state === 'on' ? (
        <RowGroup title="This device">
          <ListRow icon={<IconBell size={18} stroke={1.75} />} title="Push notifications" subtitle={isDesktopApp ? 'New mail, also while the window is closed' : `New mail, even when ${appName} is closed`} chevron={false}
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
      {!isLocalApp && <RowGroup title="Devices" footer="Every phone, tablet and computer that gets notified.">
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
        {devices.length === 0 && <ListRow title="No devices yet" subtitle={`Open ${appName} on your phone and computer and turn notifications on.`} chevron={false} />}
      </RowGroup>}
    </Page>
  );
}

// --------------------------------------------------------------- offline

function OfflinePage() {
  const appName = useAppName();
  const { data: me } = useMe();
  const accounts = useAccounts();
  const accountId = useCurrentAccountId() ?? accounts.data?.[0]?.id;
  const [busy, setBusy] = useState(false);
  const [progress, setProgress] = useState('');
  const [limit, setLimit] = useState<OfflineDownloadLimit>(() => getOfflineDownloadLimit());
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

  const applyLimit = (next: OfflineDownloadLimit) => {
    setLimit(next);
    setOfflineDownloadLimit(next);
    notifications.show({
      message: `This browser will keep ${formatOfflineLimit(next)}. Server mail stays complete.`,
      autoClose: 3500,
    });
  };

  const download = async () => {
    if (!accountId) {
      notifications.show({ color: 'red', message: 'Connect an account first' });
      return;
    }
    setBusy(true);
    setProgress('Fetching inbox…');
    try {
      const { messages, bodies } = await prefetchInbox(accountId, {
        limit,
        onProgress: (p) => {
          if (p.phase === 'lists') setProgress(`Lists ${Math.min(p.done + 1, p.total)}/${p.total}`);
          else setProgress(`Bodies ${p.done}/${p.total}`);
        },
      });
      notifications.show({
        icon: <IconCloudDownload size={16} />,
        message: `Cached ${bodies} of ${messages} message${messages === 1 ? '' : 's'} on this browser`,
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
      children: <Text size="sm">Removes the encrypted copy of mail on this browser. Mail on the server and your provider is unchanged.</Text>,
      labels: { confirm: 'Clear', cancel: 'Cancel' },
      confirmProps: { color: 'red' },
      onConfirm: async () => {
        if (!(await import('../lib/notes').then((n) => n.safeToClear()))) return;
        await clearOffline();
        if (me?.id) await ensureOfflineUser(me.id).catch(() => {});
        void import('../lib/notes').then((n) => n.reloadNotes());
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
        : `${stats.details.toLocaleString()} message${stats.details === 1 ? '' : 's'} · ${stats.lists} list page${stats.lists === 1 ? '' : 's'}`;

  const limitValue = limit === 'all' ? 'all' : String(limit);

  return (
    <Page title="Offline mail" back>
      <RowGroup
        title="How much on this browser"
        footer={`${appName} always keeps your full mailbox on the server. This setting only controls how much Inbox mail is encrypted and stored in this browser for offline use. Large or “All” downloads use more disk and take longer.`}
      >
        <Box px={16} py={12}>
          <Select
            label="Download up to"
            description="Encrypted Inbox copy on this browser only"
            data={OFFLINE_LIMIT_OPTIONS.map((o) => ({
              value: o.value === 'all' ? 'all' : String(o.value),
              label: o.value === 'all' ? 'All Inbox mail' : `${o.label} recent messages`,
            }))}
            value={limitValue}
            disabled={busy}
            allowDeselect={false}
            onChange={(v) => {
              if (!v) return;
              applyLimit(v === 'all' ? 'all' : Number(v));
            }}
          />
        </Box>
      </RowGroup>

      <RowGroup title="This device">
        <ListRow icon={<IconCloudDownload size={18} stroke={1.75} />} title="Cached mail" subtitle={subtitle} chevron={false} />
        <ListRow title="Target" subtitle={formatOfflineLimit(limit)} chevron={false} />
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
  const navigate = useNavigate();
  const { data: passkeys = [], refetch } = useQuery({ queryKey: ['passkeys'], queryFn: () => api.get<PasskeyInfo[]>('/passkeys') });
  const { data: sessions = [], refetch: refetchSessions } = useQuery({
    queryKey: ['sessions'],
    queryFn: () => api.get<AuthSession[]>('/auth/sessions'),
  });
  const [adding, setAdding] = useState(false);
  const [pw, setPw] = useState({ current: '', next: '' });
  const [pwOpen, setPwOpen] = useState(false);
  const [totpSetup, setTotpSetup] = useState<{ ceremony: string; secret: string; otpauth_url: string; qr: string; code: string } | null>(null);
  const [backupCodes, setBackupCodes] = useState<string[] | null>(null);
  const [disableOpen, setDisableOpen] = useState(false);
  const [disableForm, setDisableForm] = useState({ password: '', code: '' });
  const [regenOpen, setRegenOpen] = useState(false);
  const [regenForm, setRegenForm] = useState({ password: '', code: '' });
  const [busy2fa, setBusy2fa] = useState(false);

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
      refetchSessions();
    } catch (e) {
      notifications.show({ message: (e as Error).message });
    }
  };

  const startTotp = async () => {
    setBusy2fa(true);
    try {
      const r = await api.post<{ ceremony: string; secret: string; otpauth_url: string }>('/auth/2fa/setup/start');
      const qr = await QRCode.toDataURL(r.otpauth_url, { width: 200, margin: 2 });
      setTotpSetup({ ...r, qr, code: '' });
    } catch (e) {
      notifications.show({ message: (e as Error).message });
    } finally {
      setBusy2fa(false);
    }
  };

  const confirmTotp = async () => {
    if (!totpSetup) return;
    setBusy2fa(true);
    try {
      const r = await api.post<{ backup_codes: string[]; me: Me }>('/auth/2fa/setup/confirm', {
        ceremony: totpSetup.ceremony,
        code: totpSetup.code,
      });
      qc.setQueryData(keys.me, r.me);
      setBackupCodes(r.backup_codes);
      setTotpSetup(null);
      refetchSessions();
      notifications.show({ message: 'Two-factor authentication enabled' });
    } catch (e) {
      notifications.show({ message: (e as Error).message });
    } finally {
      setBusy2fa(false);
    }
  };

  const disableTotp = async () => {
    setBusy2fa(true);
    try {
      qc.setQueryData(keys.me, await api.post<Me>('/auth/2fa/disable', disableForm));
      setDisableOpen(false);
      setDisableForm({ password: '', code: '' });
      refetchSessions();
      notifications.show({ message: 'Two-factor authentication turned off' });
    } catch (e) {
      notifications.show({ message: (e as Error).message });
    } finally {
      setBusy2fa(false);
    }
  };

  const regenCodes = async () => {
    setBusy2fa(true);
    try {
      const r = await api.post<{ backup_codes: string[] }>('/auth/2fa/backup-codes', regenForm);
      setBackupCodes(r.backup_codes);
      setRegenOpen(false);
      setRegenForm({ password: '', code: '' });
    } catch (e) {
      notifications.show({ message: (e as Error).message });
    } finally {
      setBusy2fa(false);
    }
  };

  const revokeSession = async (s: AuthSession) => {
    try {
      const r = await api.del<{ ok: boolean; current?: boolean }>(`/auth/sessions/${s.id}`);
      if (r.current) {
        qc.clear();
        window.location.replace('/');
        return;
      }
      refetchSessions();
    } catch (e) {
      notifications.show({ message: (e as Error).message });
    }
  };

  return (
    <Page title="Security" back>
      {me?.requires_2fa_setup && (
        <RowGroup title="Required" footer="This server requires two-factor authentication or a passkey before you can use mail.">
          <ListRow
            tint="#ff9f0a"
            icon={<IconKey size={17} stroke={1.75} color="#fff" />}
            title="Set up 2FA or a passkey"
            subtitle="Add an authenticator app below, or a passkey"
            chevron={false}
          />
        </RowGroup>
      )}

      <RowGroup title="Two-factor authentication" footer="Authenticator apps add a code after your password. Passkeys stay a separate, phishing-resistant sign-in.">
        <ListRow
          icon={<IconKey size={18} stroke={1.75} />}
          title={me?.totp_enabled ? 'Authenticator app' : 'Turn on authenticator app'}
          subtitle={me?.totp_enabled ? 'On · codes required for password sign-in' : 'Use Authy, 1Password, Google Authenticator…'}
          chevron={!me?.totp_enabled}
          onClick={me?.totp_enabled ? undefined : startTotp}
        />
        {me?.totp_enabled && (
          <>
            <ListRow title="Regenerate backup codes" chevron={false} onClick={() => setRegenOpen(true)} />
            <ListRow title="Turn off 2FA" danger chevron={false} onClick={() => setDisableOpen(true)} />
          </>
        )}
      </RowGroup>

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
                        qc.invalidateQueries({ queryKey: keys.me });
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

      <RowGroup
        title="Signed-in devices"
        footer="Every browser or phone where you're signed in. Signing out a device ends that session immediately."
      >
        {sessions.map((s) => {
          const mobile = /iphone|ipad|android/i.test(s.device);
          const seen = s.last_seen_at ?? s.created_at;
          return (
            <ListRow
              key={s.id}
              icon={mobile ? <IconDeviceMobile size={18} stroke={1.75} /> : <IconDeviceDesktop size={18} stroke={1.75} />}
              title={s.device}
              subtitle={`${s.current ? 'This device · ' : ''}${s.ip ? `${s.ip} · ` : ''}active ${fromRelative(Date.parse(seen) / 1000)}`}
              chevron={false}
              right={
                <Circle
                  size={36}
                  label={s.current ? 'Sign out this device' : 'Sign out device'}
                  onClick={() =>
                    modals.openConfirmModal({
                      title: s.current ? 'Sign out this device?' : `Sign out ${s.device}?`,
                      children: s.current ? (
                        <Text size="sm">You'll need to sign in again on this browser.</Text>
                      ) : undefined,
                      labels: { confirm: 'Sign out', cancel: 'Cancel' },
                      confirmProps: { color: 'red' },
                      onConfirm: () => revokeSession(s),
                    })
                  }
                >
                  <IconLogout size={16} stroke={1.75} />
                </Circle>
              }
            />
          );
        })}
        {sessions.length === 0 && <ListRow title="No sessions" chevron={false} />}
        <ListRow
          title="Sign out other devices"
          subtitle="Keep this one, end every other session"
          chevron={false}
          onClick={() =>
            modals.openConfirmModal({
              title: 'Sign out other devices?',
              labels: { confirm: 'Sign out others', cancel: 'Cancel' },
              confirmProps: { color: 'red' },
              onConfirm: async () => {
                try {
                  await api.post('/auth/sessions/revoke-others');
                  refetchSessions();
                  notifications.show({ message: 'Other devices signed out' });
                } catch (e) {
                  notifications.show({ message: (e as Error).message });
                }
              },
            })
          }
        />
        <ListRow
          title="Sign out everywhere"
          danger
          chevron={false}
          onClick={() =>
            modals.openConfirmModal({
              title: 'Sign out everywhere?',
              children: <Text size="sm">Ends every session, including this one.</Text>,
              labels: { confirm: 'Sign out everywhere', cancel: 'Cancel' },
              confirmProps: { color: 'red' },
              onConfirm: async () => {
                try {
                  await api.post('/auth/sessions/revoke-all');
                  qc.clear();
                  window.location.replace('/');
                } catch (e) {
                  notifications.show({ message: (e as Error).message });
                }
              },
            })
          }
        />
      </RowGroup>

      <ConnectedLogins />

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

      <Sheet opened={!!totpSetup} onClose={() => setTotpSetup(null)} title="Set up authenticator">
        {totpSetup && (
          <Stack>
            <Text size="sm" c="dimmed">
              Scan this with your authenticator app, or enter the key manually.
            </Text>
            <Box ta="center">
              <img src={totpSetup.qr} alt="Authenticator QR code" width={200} height={200} style={{ borderRadius: 12 }} />
            </Box>
            <TextInput label="Secret key" value={totpSetup.secret} readOnly onFocus={(e) => e.currentTarget.select()} />
            <TextInput
              label="Verification code"
              placeholder="123456"
              autoComplete="one-time-code"
              inputMode="numeric"
              value={totpSetup.code}
              onChange={(e) => setTotpSetup({ ...totpSetup, code: e.currentTarget.value })}
            />
            <Button size="lg" fullWidth loading={busy2fa} disabled={totpSetup.code.trim().length < 6} onClick={confirmTotp}>
              Enable 2FA
            </Button>
          </Stack>
        )}
      </Sheet>

      <Sheet opened={!!backupCodes} onClose={() => setBackupCodes(null)} title="Backup codes">
        {backupCodes && (
          <Stack>
            <Text size="sm" c="dimmed">
              Save these somewhere safe. Each code works once if you lose your authenticator.
            </Text>
            <Box
              p={12}
              style={{
                fontFamily: 'ui-monospace, SFMono-Regular, Menlo, monospace',
                fontSize: 15,
                lineHeight: 1.7,
                background: 'var(--pm-fill)',
                borderRadius: 12,
              }}
            >
              {backupCodes.map((c) => (
                <div key={c}>{c}</div>
              ))}
            </Box>
            <Button
              variant="default"
              onClick={async () => {
                await navigator.clipboard.writeText(backupCodes.join('\n'));
                notifications.show({ message: 'Copied' });
              }}
            >
              Copy codes
            </Button>
            <Button
              size="lg"
              fullWidth
              onClick={() => {
                setBackupCodes(null);
                if (me?.requires_2fa_setup === false) navigate('/settings/security');
              }}
            >
              Done
            </Button>
          </Stack>
        )}
      </Sheet>

      <Sheet opened={disableOpen} onClose={() => setDisableOpen(false)} title="Turn off 2FA">
        <Stack>
          <PasswordInput label="Password" value={disableForm.password} onChange={(e) => setDisableForm({ ...disableForm, password: e.currentTarget.value })} autoComplete="current-password" />
          <TextInput label="Authenticator or backup code" value={disableForm.code} onChange={(e) => setDisableForm({ ...disableForm, code: e.currentTarget.value })} autoComplete="one-time-code" />
          <Button size="lg" fullWidth color="red" loading={busy2fa} onClick={disableTotp}>
            Turn off
          </Button>
        </Stack>
      </Sheet>

      <Sheet opened={regenOpen} onClose={() => setRegenOpen(false)} title="New backup codes">
        <Stack>
          <PasswordInput label="Password" value={regenForm.password} onChange={(e) => setRegenForm({ ...regenForm, password: e.currentTarget.value })} autoComplete="current-password" />
          <TextInput label="Authenticator code" value={regenForm.code} onChange={(e) => setRegenForm({ ...regenForm, code: e.currentTarget.value })} autoComplete="one-time-code" />
          <Button size="lg" fullWidth loading={busy2fa} onClick={regenCodes}>
            Generate new codes
          </Button>
        </Stack>
      </Sheet>
    </Page>
  );
}

function ConnectedLogins() {
  const appName = useAppName();
  const { data: providers } = useOAuthProviders();
  const { data: logins = [], refetch } = useQuery({ queryKey: ['logins'], queryFn: () => api.get<ConnectedLogin[]>('/auth/logins') });
  if (!providers?.login.length && logins.length === 0) return null;
  const nameOf = (id: string) => providers?.login.find((p) => p.id === id)?.name ?? PROVIDER_NAMES[id] ?? id;
  return (
    <RowGroup title="Sign-in with" footer={`Use these to sign in to ${appName}. They don't connect a mailbox.`}>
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

export function SettingsPage() {
  const { tab } = useParams();
  switch (tab) {
    case 'accounts':
      return <AccountsPage />;
    case 'identities':
      return <IdentitiesPage />;
    case 'notifications':
      return <NotificationsPage />;
    case 'computer':
      return isDesktopApp ? (
        <Page title="This computer" back>
          <DesktopSettings />
        </Page>
      ) : (
        <Navigate to="/settings" replace />
      );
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
      return <Navigate to="/contacts" replace />;
    case 'encryption':
      return <SuiteEncryptionPage Page={Page} />;
    case 'ai':
      return <AiSettingsPage Page={Page} />;
    case 'vacation':
      return <SuiteVacationPage Page={Page} />;
    case 'labels':
      return <SuiteLabelsPage Page={Page} />;
    case 'appearance':
      return <AppearancePage Page={Page} />;
    case 'server':
    case 'admin':
      return <Navigate to="/admin" replace />;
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
