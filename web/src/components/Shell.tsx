import { useEffect, useRef, useState, type ReactNode } from 'react';
import { Box, Button, Menu, Stack, Text, UnstyledButton, useMantineColorScheme, useComputedColorScheme } from '@mantine/core';
import { useDebouncedCallback, useMediaQuery } from '@mantine/hooks';
import { notifications } from '@mantine/notifications';
import { useQueryClient } from '@tanstack/react-query';
import {
  IconAlarm,
  IconAlertOctagon,
  IconClock,
  IconArchive,
  IconAt,
  IconBell,
  IconLayoutList,
  IconMail,
  IconShare2,
  IconStar,
  IconX,
  IconFile,
  IconFolder,
  IconInbox,
  IconLogout,
  IconMoon,
  IconPencil,
  IconPlus,
  IconSearch,
  IconSend,
  IconSettings,
  IconSun,
  IconTrash,
} from '@tabler/icons-react';
import { useLocation, useNavigate, useParams, useSearchParams } from 'react-router';
import { api, type Account, type Folder } from '../lib/api';
import { encodeFolder } from '../lib/format';
import { useAccounts, useFolders, useIdentities, useMe, useOutbox, useSnoozed } from '../hooks/data';
import { useCompose } from './Compose';
import { ListRow, Logo, Sheet, IdentityMark, SelfAvatar } from './ui';
import { PushCard, usePushState } from './PushCard';
import { getOfflineStatus, subscribeOfflineStatus, type OfflineStatus } from '../lib/offline';
import { enablePush } from '../lib/push';

export const FOLDER_ICONS: Record<string, typeof IconInbox> = {
  inbox: IconInbox,
  sent: IconSend,
  drafts: IconFile,
  trash: IconTrash,
  junk: IconAlertOctagon,
  archive: IconArchive,
};

export const folderIcon = (f: Folder) => (f.special && FOLDER_ICONS[f.special]) || IconFolder;

const LAST = 'pm-last-account';
export const rememberAccount = (id: number) => {
  try {
    localStorage.setItem(LAST, String(id));
  } catch {
    /* storage unavailable */
  }
};
export function useCurrentAccountId(): number | undefined {
  const params = useParams();
  const { data: accounts } = useAccounts();
  const fromUrl = Number(params.accountId);
  if (fromUrl) return fromUrl;
  let stored: number | undefined;
  try {
    stored = Number(localStorage.getItem(LAST)) || undefined;
  } catch {
    stored = undefined;
  }
  if (stored && accounts?.some((a) => a.id === stored)) return stored;
  return accounts?.[0]?.id;
}

export const useIsDesktop = () => useMediaQuery('(min-width: 62em)', window.matchMedia('(min-width: 62em)').matches);

// ---------------------------------------------------------------- sidebar

function AccountNav({ account, showName }: { account: Account; showName: boolean }) {
  const { data: folders = [], isLoading } = useFolders(account.id);
  const params = useParams();
  const [search] = useSearchParams();
  const navigate = useNavigate();
  const active = Number(params.accountId) === account.id ? (params.folder ? decodeURIComponent(params.folder) : undefined) : undefined;
  return (
    <Stack gap={2}>
      {showName && (
        <Text className="pm-eyebrow" px={12} pt={12} pb={4} truncate>
          {account.name}
        </Text>
      )}
      {isLoading && (
        <Text fz={13} c="dimmed" px={12} py={8}>
          Loading…
        </Text>
      )}
      {folders
        .filter((f) => f.selectable && f.path !== 'Snoozed')
        .map((f) => {
          const Icon = folderIcon(f);
          const depth = f.delimiter ? f.path.split(f.delimiter).length - 1 : 0;
          return (
            <button
              key={f.path}
              className="pm-navitem"
              data-active={active === f.path && !search.get('to')}
              style={{ paddingLeft: 12 + depth * 16 }}
              onClick={() => navigate(`/mail/${account.id}/${encodeFolder(f.path)}`)}
            >
              <Icon size={20} stroke={1.75} />
              <span style={{ overflow: 'hidden', textOverflow: 'ellipsis', whiteSpace: 'nowrap' }}>{f.special === 'inbox' ? 'Inbox' : f.name}</span>
              {f.unread ? <span className="pm-count">{f.unread}</span> : null}
            </button>
          );
        })}
    </Stack>
  );
}

function UserMenu() {
  const { data: me } = useMe();
  const navigate = useNavigate();
  const qc = useQueryClient();
  const { setColorScheme } = useMantineColorScheme();
  const scheme = useComputedColorScheme('dark');
  const logout = async () => {
    await api.post('/auth/logout').catch(() => {});
    const { clearOffline } = await import('../lib/offline');
    await clearOffline().catch(() => {});
    qc.clear();
    window.location.replace('/');
  };
  return (
    <Menu position="top-start" width={232}>
      <Menu.Target>
        <UnstyledButton className="pm-navitem" style={{ height: 56 }}>
          <SelfAvatar name={me?.name} version={me?.avatar} size={32} plain />
          <span style={{ minWidth: 0 }}>
            <Text fz={15} fw={600} c="var(--pm-text)" truncate>
              {me?.name}
            </Text>
            <Text fz={11} c="dimmed" truncate>
              {me?.email}
            </Text>
          </span>
        </UnstyledButton>
      </Menu.Target>
      <Menu.Dropdown>
        <Menu.Item leftSection={<IconSettings size={16} />} onClick={() => navigate('/settings')}>
          Settings
        </Menu.Item>
        <Menu.Item leftSection={scheme === 'dark' ? <IconSun size={16} /> : <IconMoon size={16} />} onClick={() => setColorScheme(scheme === 'dark' ? 'light' : 'dark')}>
          {scheme === 'dark' ? 'Light mode' : 'Dark mode'}
        </Menu.Item>
        <Menu.Divider />
        <Menu.Item leftSection={<IconLogout size={16} />} onClick={logout}>
          Sign out
        </Menu.Item>
      </Menu.Dropdown>
    </Menu>
  );
}

export function Sidebar() {
  const { data: accounts = [] } = useAccounts();
  const { data: identities = [] } = useIdentities();
  const navigate = useNavigate();
  const location = useLocation();
  const [search] = useSearchParams();
  const compose = useCompose();
  const accountId = useCurrentAccountId();
  const currentTo = search.get('to');
  const { data: outbox = [] } = useOutbox();
  const { data: snoozed = [] } = useSnoozed();
  const addresses = identities.filter((i) => i.wildcard || !accounts.some((a) => a.email === i.email));

  return (
    <nav className="pm-sidebar" aria-label="Main">
      <Box px={12} pb={20}>
        <Logo size={26} />
      </Box>
      <Button size="md" fullWidth leftSection={<IconPencil size={18} />} onClick={() => compose({ mode: 'new', accountId })} mb={16}>
        Compose
      </Button>
      <Box className="pm-scroll" style={{ flex: 1, minHeight: 0, margin: '0 -4px', padding: '0 4px' }}>
        <Stack gap={2} mb={accounts.length > 1 ? 8 : 0}>
          {accounts.length > 1 && (
            <button className="pm-navitem" data-active={location.pathname.startsWith('/mail/all')} onClick={() => navigate('/mail/all/INBOX')}>
              <IconInbox size={20} stroke={1.75} />
              All inboxes
            </button>
          )}
        </Stack>
        <Stack gap={4}>
          {accounts.map((a) => (
            <AccountNav key={a.id} account={a} showName={accounts.length > 1} />
          ))}
        </Stack>
        <Stack gap={2} mt={12}>
          <button className="pm-navitem" data-active={location.pathname === '/outbox'} onClick={() => navigate('/outbox')}>
            <IconClock size={20} stroke={1.75} />
            Scheduled
            {outbox.length ? <span className="pm-count">{outbox.length}</span> : null}
          </button>
          <button className="pm-navitem" data-active={location.pathname === '/snoozed'} onClick={() => navigate('/snoozed')}>
            <IconAlarm size={20} stroke={1.75} />
            Snoozed
            {snoozed.length ? <span className="pm-count">{snoozed.length}</span> : null}
          </button>
        </Stack>
        {addresses.length > 0 && (
          <Stack gap={2} mt={20}>
            <Text className="pm-eyebrow" px={12} pb={4}>
              Addresses
            </Text>
            {addresses.map((i) => (
              <button
                key={i.id}
                className="pm-navitem"
                data-active={currentTo === i.email}
                onClick={() => navigate(`/mail/${i.account_id}/INBOX?to=${encodeURIComponent(i.email)}`)}
              >
                <IdentityMark identity={i} address={i.email.replace('*', 'x')} size={20} />
                <span style={{ overflow: 'hidden', textOverflow: 'ellipsis', whiteSpace: 'nowrap', fontSize: 13 }}>{i.email}</span>
              </button>
            ))}
            <button className="pm-navitem" onClick={() => navigate('/settings/identities')}>
              <IconPlus size={18} stroke={1.75} />
              <span style={{ fontSize: 13 }}>Add address</span>
            </button>
          </Stack>
        )}
      </Box>
      <Stack gap={8} pt={12}>
        <PushCard compact />
        <button className="pm-navitem" data-active={location.pathname.startsWith('/settings')} onClick={() => navigate('/settings')}>
          <IconSettings size={20} stroke={1.75} />
          Settings
        </button>
        <UserMenu />
      </Stack>
    </nav>
  );
}

// ---------------------------------------------------------------- tab bar

export function TabBar() {
  const navigate = useNavigate();
  const location = useLocation();
  const [search] = useSearchParams();
  const accountId = useCurrentAccountId();
  const path = location.pathname;
  const onMail = path.startsWith('/mail');
  const unread = search.get('unread') === '1';
  const starred = search.get('flagged') === '1';
  const base = accountId ? `/mail/${accountId}/INBOX` : '/';
  const tabs = [
    { key: 'inbox', label: 'Inbox', icon: IconInbox, active: onMail && !unread && !starred, go: () => navigate(base) },
    { key: 'unread', label: 'Unread', icon: IconMail, active: onMail && unread, go: () => navigate(`${base}?unread=1`) },
    { key: 'starred', label: 'Starred', icon: IconStar, active: onMail && starred, go: () => navigate(`${base}?flagged=1`) },
    { key: 'addresses', label: 'Addresses', icon: IconAt, active: path.startsWith('/addresses'), go: () => navigate('/addresses') },
  ];
  return (
    <nav className="pm-tabbar2" aria-label="Main" style={{ ['--pm-tab-i' as string]: Math.max(0, tabs.findIndex((t) => t.active)) }}>
      {tabs.some((t) => t.active) && <span className="pm-tab-lens" aria-hidden />}
      {tabs.map((t) => (
        <button key={t.key} className="pm-tab" data-active={t.active} onClick={t.go} aria-current={t.active ? 'page' : undefined}>
          <t.icon size={22} stroke={t.active ? 2 : 1.6} />
          {t.label}
        </button>
      ))}
    </nav>
  );
}

/** Phone top bar: avatar (profile) · search pill · mailbox picker · compose. */
export function TopBar({ onFolders, searchMode }: { onFolders?: () => void; searchMode?: boolean }) {
  const { data: me } = useMe();
  const navigate = useNavigate();
  const compose = useCompose();
  const accountId = useCurrentAccountId();
  const [params, setParams] = useSearchParams();
  const [q, setQ] = useState(params.get('q') || '');
  const [searching, setSearching] = useState(!!params.get('q') || !!searchMode);
  useEffect(() => {
    if (!params.get('q') && !searchMode && document.activeElement !== inputRef.current) setSearching(false);
  }, [params, searchMode]);
  const inputRef = useRef<HTMLInputElement>(null);
  const apply = useDebouncedCallback((v: string) => {
    const p = new URLSearchParams(params);
    v.trim() ? p.set('q', v.trim()) : p.delete('q');
    setParams(p, { replace: true });
  }, 400);
  useEffect(() => {
    if (searching) inputRef.current?.focus();
  }, [searching]);
  const cancel = () => {
    setQ('');
    setSearching(false);
    const p = new URLSearchParams(params);
    p.delete('q');
    setParams(p, { replace: true });
  };
  return (
    <div className="pm-topbar pm-topbar-glass">
      {!searching && (
        <button className="pm-glass-btn" style={{ padding: 0, overflow: 'hidden' }} onClick={() => navigate('/settings')} aria-label="Profile">
          <SelfAvatar name={me?.name} version={me?.avatar} size={48} plain />
        </button>
      )}
      <label className="pm-glass-btn pm-searchpill" onClick={() => setSearching(true)}>
        <IconSearch size={22} stroke={2} style={{ flexShrink: 0, color: 'var(--pm-text)' }} />
        {searching ? (
          <input
            ref={inputRef}
            value={q}
            onChange={(e) => {
              setQ(e.currentTarget.value);
              apply(e.currentTarget.value);
            }}
            placeholder="Search mail"
            enterKeyHint="search"
            aria-label="Search mail"
          />
        ) : (
          <span>Search</span>
        )}
      </label>
      {searching ? (
        <button className="pm-glass-btn" style={{ padding: '0 16px', fontSize: 15, fontWeight: 600 }} onClick={cancel}>
          Cancel
        </button>
      ) : (
        <>
          {onFolders && (
            <button className="pm-glass-btn" onClick={onFolders} aria-label="Mailboxes">
              <IconLayoutList size={22} stroke={1.9} />
            </button>
          )}
          <button className="pm-glass-btn" onClick={() => compose({ mode: 'new', accountId })} aria-label="Compose">
            <IconPlus size={24} stroke={2} />
          </button>
        </>
      )}
    </div>
  );
}

const PROMO_KEY = 'pm-promo-dismissed';

/** Dismissible card at the top of the inbox (turn on notifications / install on iPhone). */
export function PromoCard() {
  const { state, refresh } = usePushState();
  const [dismissed, setDismissed] = useState(() => {
    try {
      return localStorage.getItem(PROMO_KEY) === '1';
    } catch {
      return false;
    }
  });
  const [busy, setBusy] = useState(false);
  if (dismissed || !state || !['off', 'ios-needs-install'].includes(state)) return null;
  const close = () => {
    setDismissed(true);
    try {
      localStorage.setItem(PROMO_KEY, '1');
    } catch {
      /* ignore */
    }
  };
  const ios = state === 'ios-needs-install';
  const turnOn = async () => {
    setBusy(true);
    try {
      await enablePush();
      close();
    } catch (e) {
      notifications.show({ message: (e as Error).message });
    } finally {
      setBusy(false);
      refresh();
    }
  };
  return (
    <div className="pm-promo pm-rise">
      <span className="pm-promo-art" aria-hidden>
        {ios ? <IconShare2 size={20} stroke={1.75} /> : <IconBell size={20} stroke={1.75} />}
      </span>
      <div style={{ flex: 1, minWidth: 0 }}>
        <Text fz={15} fw={600} lh="20px" truncate>
          {ios ? 'Add to Home Screen' : 'Get notified'}
        </Text>
        <Text fz={13} c="dimmed" lh="18px" truncate>
          {ios ? 'Share → Add to Home Screen' : 'New mail on this device'}
        </Text>
      </div>
      {!ios && (
        <Button size="xs" radius="xl" loading={busy} onClick={turnOn}>
          Turn on
        </Button>
      )}
      <button className="pm-promo-close" onClick={close} aria-label="Dismiss">
        <IconX size={16} />
      </button>
    </div>
  );
}

// ---------------------------------------------------------------- frames

/** Page frame for non-mail pages: sidebar on desktop, tab bar on phones. */
/** One-line status when the network is down or mail is served from the sealed device cache. */
export function OfflineBanner() {
  const [status, setStatus] = useState<OfflineStatus>(() => getOfflineStatus());
  useEffect(() => subscribeOfflineStatus(setStatus), []);
  if (status.online && !status.fromCache) return null;
  const label = !status.online ? (status.fromCache ? 'Offline · cached' : 'Offline') : 'Showing cached mail';
  return (
    <div className="pm-offline-banner" role="status">
      {label}
    </div>
  );
}

export function AppFrame({ children }: { children: ReactNode }) {
  const desktop = useIsDesktop();
  if (desktop) {
    return (
      <div style={{ display: 'flex', height: '100dvh' }}>
        <Sidebar />
        <main className="pm-scroll" style={{ flex: 1, minWidth: 0, padding: '12px 12px 12px 0' }}>
          <div className="pm-card-xl" style={{ minHeight: '100%' }}>
            <OfflineBanner />
            {children}
          </div>
        </main>
      </div>
    );
  }
  return (
    <>
      <main className="pm-has-tabbar2" style={{ minHeight: '100dvh', paddingTop: 'var(--pm-safe-top)' }}>
        <OfflineBanner />
        {children}
      </main>
      <TabBar />
    </>
  );
}

// --------------------------------------------------- folder picker sheet

export function FolderSheet({ opened, onClose }: { opened: boolean; onClose: () => void }) {
  const { data: accounts = [] } = useAccounts();
  const { data: outbox = [] } = useOutbox();
  const { data: snoozed = [] } = useSnoozed();
  const navigate = useNavigate();
  const go = (to: string) => {
    navigate(to);
    onClose();
  };
  return (
    <Sheet opened={opened} onClose={onClose} title="Mailboxes" size="auto">
      <Stack gap={20}>
        <div className="pm-card pm-group" style={{ background: 'var(--pm-sunken)', boxShadow: 'none' }}>
          {accounts.length > 1 && <ListRow icon={<IconInbox size={18} stroke={1.75} />} title="All inboxes" chevron={false} onClick={() => go('/mail/all/INBOX')} />}
          <ListRow icon={<IconClock size={18} stroke={1.75} />} title="Scheduled" chevron={false} right={outbox.length ? <span className="pm-count">{outbox.length}</span> : undefined} onClick={() => go('/outbox')} />
          <ListRow icon={<IconAlarm size={18} stroke={1.75} />} title="Snoozed" chevron={false} right={snoozed.length ? <span className="pm-count">{snoozed.length}</span> : undefined} onClick={() => go('/snoozed')} />
        </div>
        {accounts.map((a) => (
          <FolderGroup key={a.id} account={a} showName={accounts.length > 1} onPick={onClose} />
        ))}
      </Stack>
    </Sheet>
  );
}

function FolderGroup({ account, showName, onPick }: { account: Account; showName: boolean; onPick: () => void }) {
  const { data: folders = [] } = useFolders(account.id);
  const navigate = useNavigate();
  const params = useParams();
  const active = Number(params.accountId) === account.id ? decodeURIComponent(params.folder || '') : '';
  return (
    <div>
      {showName && (
        <Text className="pm-eyebrow" px={4} mb={8}>
          {account.name}
        </Text>
      )}
      <div className="pm-card pm-group" style={{ background: 'var(--pm-sunken)', boxShadow: 'none' }}>
        {folders
          .filter((f) => f.selectable && f.path !== 'Snoozed')
          .map((f) => {
            const Icon = folderIcon(f);
            return (
              <ListRow
                key={f.path}
                icon={<Icon size={18} stroke={1.75} />}
                title={f.special === 'inbox' ? 'Inbox' : f.name}
                active={active === f.path}
                chevron={false}
                right={f.unread ? <span className="pm-count">{f.unread}</span> : undefined}
                onClick={() => {
                  navigate(`/mail/${account.id}/${encodeFolder(f.path)}`);
                  onPick();
                }}
              />
            );
          })}
      </div>
    </div>
  );
}

/** Keeps the browser's theme-color in sync with the canvas so the phone status bar matches. */
export function ThemeColorSync() {
  const scheme = useComputedColorScheme('dark');
  useEffect(() => {
    document.querySelector('meta[name="theme-color"]')?.setAttribute('content', scheme === 'dark' ? '#000000' : '#f4f4f6');
    document.documentElement.style.background = scheme === 'dark' ? '#000000' : '#f4f4f6';
  }, [scheme]);
  return null;
}
