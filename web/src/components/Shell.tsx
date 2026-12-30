import { useEffect, useRef, useState, type DragEvent, type PointerEvent as ReactPointerEvent, type ReactNode } from 'react';
import { Box, Button, Menu, SegmentedControl, Stack, Text, UnstyledButton, useMantineColorScheme, useComputedColorScheme } from '@mantine/core';
import { useDebouncedCallback, useMediaQuery } from '@mantine/hooks';
import { notifications } from '@mantine/notifications';
import { useQuery, useQueryClient } from '@tanstack/react-query';
import {
  IconAlarm,
  IconAlertOctagon,
  IconClock,
  IconArchive,
  IconAt,
  IconBell,
  IconCopy,
  IconDots,
  IconFolderPlus,
  IconLayoutList,
  IconMail,
  IconShare2,
  IconX,
  IconFile,
  IconFolder,
  IconInbox,
  IconLogout,
  IconMoon,
  IconPencilPlus,
  IconPlus,
  IconRefresh,
  IconSearch,
  IconSend,
  IconChevronDown,
  IconSettings,
  IconSparkles,
  IconShieldLock,
  IconSun,
  IconTrash,
  IconCalendar,
  IconAddressBook,
  IconChecklist,
  IconNews,
  IconNotebook,
  IconNotes,
} from '@tabler/icons-react';
import { useLocation, useNavigate, useParams, useSearchParams } from 'react-router';
import { api, type Account, type Folder } from '../lib/api';
import { encodeFolder } from '../lib/format';
import { folderTree } from '../lib/folderTree';
import { SyncStatus } from './SyncStatus';
import { DISMISS, LOCAL, prefsSynced, putPrefs, writeLocal } from '../lib/userPrefs';
import { keys, useAccounts, useFolders, useIdentities, useMe, useOutbox, usePrefs, useSavePrefs, useSnoozed } from '../hooks/data';
import { applyLook } from './Backdrop';
import { useCompose } from './Compose';
import { ContextMenu, useContextMenu } from './ContextMenu';
import { FolderMenuItems, useFolderActions } from './FolderActions';
import { canDrop, mailDrag } from '../lib/mailDrag';
import { Count, ListMotion, calm, useGlidingHighlight } from './ListMotion';
import { Logo } from './Logo';
import { ListRow, Sheet, IdentityMark, SelfAvatar } from './ui';
import { PushCard, usePushState } from './PushCard';
import { getOfflineStatus, subscribeOfflineStatus, type OfflineStatus } from '../lib/offline';
import { enablePush } from '../lib/push';
import { appServer, disconnectServer, getDesktop, isDesktopApp, isLocalApp, showPlace } from '../lib/desktop';

const COLLAPSED_KEY = LOCAL.collapsed;

function readCollapsed(): Record<string, boolean> {
  try {
    return JSON.parse(localStorage.getItem(COLLAPSED_KEY) || '{}') as Record<string, boolean>;
  } catch {
    return {};
  }
}

function useAccountCollapsed(accountId: number, forceOpen: boolean) {
  const { data: prefs } = usePrefs();
  const savePrefs = useSavePrefs();
  const [collapsed, setCollapsed] = useState(() => !!readCollapsed()[String(accountId)]);
  // the server copy wins once this browser's old settings were uploaded
  const serverList = prefs?.collapsed_accounts;
  useEffect(() => {
    if (serverList && prefsSynced()) setCollapsed(serverList.includes(accountId));
  }, [serverList, accountId]);
  useEffect(() => {
    if (forceOpen && collapsed) setCollapsed(false);
  }, [forceOpen, collapsed]);
  const toggle = () => {
    const next = !collapsed;
    setCollapsed(next);
    const map = readCollapsed();
    if (next) map[String(accountId)] = true;
    else delete map[String(accountId)];
    writeLocal(COLLAPSED_KEY, JSON.stringify(map));
    const ids = new Set(serverList ?? Object.keys(map).map(Number));
    if (next) ids.add(accountId);
    else ids.delete(accountId);
    void savePrefs({ collapsed_accounts: [...ids] }).catch(() => {});
  };
  return { collapsed: forceOpen ? false : collapsed, toggle };
}

export const FOLDER_ICONS: Record<string, typeof IconInbox> = {
  inbox: IconInbox,
  sent: IconSend,
  drafts: IconFile,
  trash: IconTrash,
  junk: IconAlertOctagon,
  archive: IconArchive,
};

// Standard names for special folders, whatever language the server uses (like Apple Mail).
const SPECIAL_LABELS: Record<string, string> = {
  inbox: 'Inbox',
  drafts: 'Drafts',
  sent: 'Sent',
  archive: 'Archive',
  junk: 'Junk',
  trash: 'Trash',
};

export const folderLabel = (f: Pick<Folder, 'special' | 'name'>) => (f.special && SPECIAL_LABELS[f.special]) || f.name;

export const folderIcon = (f: Folder) => (f.special && FOLDER_ICONS[f.special]) || IconFolder;

const LAST = LOCAL.lastAccount;
export const rememberAccount = (id: number) => {
  let prev: string | null = null;
  try {
    prev = localStorage.getItem(LAST);
  } catch {
    /* storage unavailable */
  }
  if (prev === String(id)) return;
  writeLocal(LAST, String(id));
  void putPrefs({ last_account: id });
};
export function useCurrentAccountId(): number | undefined {
  const params = useParams();
  const { data: accounts } = useAccounts();
  const { data: prefs } = usePrefs();
  const fromUrl = Number(params.accountId);
  if (fromUrl) return fromUrl;
  let stored: number | undefined;
  try {
    stored = Number(localStorage.getItem(LAST)) || undefined;
  } catch {
    stored = undefined;
  }
  if (stored && accounts?.some((a) => a.id === stored)) return stored;
  // a fresh device: start where you left off elsewhere
  const remote = prefs?.last_account ?? undefined;
  if (remote && accounts?.some((a) => a.id === remote)) return remote;
  return accounts?.[0]?.id;
}

export const useIsDesktop = () => useMediaQuery('(min-width: 62em)', window.matchMedia('(min-width: 62em)').matches);

// ---------------------------------------------------------------- sidebar

const SIDEBAR_WIDTH_KEY = LOCAL.sidebarWidth;
const SIDEBAR_WIDTH_DEFAULT = 248;
const SIDEBAR_WIDTH_MIN = 200;
const SIDEBAR_WIDTH_MAX = 420;

function readSidebarWidth(): number {
  try {
    const n = Number(localStorage.getItem(SIDEBAR_WIDTH_KEY));
    if (Number.isFinite(n)) return Math.min(SIDEBAR_WIDTH_MAX, Math.max(SIDEBAR_WIDTH_MIN, Math.round(n)));
  } catch {
    /* storage unavailable */
  }
  return SIDEBAR_WIDTH_DEFAULT;
}

function useSidebarWidth() {
  const [width, setWidth] = useState(readSidebarWidth);
  const dragging = useRef(false);
  const startX = useRef(0);
  const startW = useRef(SIDEBAR_WIDTH_DEFAULT);
  const { data: prefs } = usePrefs();
  const savePrefs = useSavePrefs();
  const serverWidth = prefs?.sidebar_width;

  // follow the server copy (another device may have resized it), but never mid-drag
  useEffect(() => {
    if (serverWidth && prefsSynced() && !dragging.current) setWidth(serverWidth);
  }, [serverWidth]);

  const persist = useDebouncedCallback((w: number) => {
    writeLocal(SIDEBAR_WIDTH_KEY, String(w));
    void savePrefs({ sidebar_width: w }).catch(() => {});
  }, 400);

  useEffect(() => {
    const onMove = (e: PointerEvent) => {
      if (!dragging.current) return;
      const next = Math.min(
        SIDEBAR_WIDTH_MAX,
        Math.max(SIDEBAR_WIDTH_MIN, Math.round(startW.current + (e.clientX - startX.current))),
      );
      setWidth(next);
      persist(next);
    };
    const onUp = () => {
      if (!dragging.current) return;
      dragging.current = false;
      document.body.style.removeProperty('cursor');
      document.body.style.removeProperty('user-select');
    };
    window.addEventListener('pointermove', onMove);
    window.addEventListener('pointerup', onUp);
    window.addEventListener('pointercancel', onUp);
    return () => {
      window.removeEventListener('pointermove', onMove);
      window.removeEventListener('pointerup', onUp);
      window.removeEventListener('pointercancel', onUp);
    };
  }, [persist]);

  const onResizePointerDown = (e: ReactPointerEvent) => {
    if (e.button !== 0) return;
    e.preventDefault();
    dragging.current = true;
    startX.current = e.clientX;
    startW.current = width;
    document.body.style.cursor = 'col-resize';
    document.body.style.userSelect = 'none';
  };

  const onResizeDoubleClick = () => {
    setWidth(SIDEBAR_WIDTH_DEFAULT);
    persist(SIDEBAR_WIDTH_DEFAULT);
  };

  return { width, onResizePointerDown, onResizeDoubleClick };
}

/** Collapsed parent folders of one account, remembered on this device. */
function useCollapsedFolders(accountId: number) {
  const key = `pm-folders-collapsed:${accountId}`;
  const [set, setSet] = useState<Set<string>>(() => {
    try {
      return new Set(JSON.parse(localStorage.getItem(key) || '[]') as string[]);
    } catch {
      return new Set();
    }
  });
  const toggle = (path: string) =>
    setSet((cur) => {
      const next = new Set(cur);
      if (!next.delete(path)) next.add(path);
      try {
        localStorage.setItem(key, JSON.stringify([...next]));
      } catch {
        /* storage full or disabled: still works for this session */
      }
      return next;
    });
  return [set, toggle] as const;
}

/** Folder rows as drop targets for mail; staying over a closed row for a moment opens it. */
function useMailDrop(accountId: number) {
  const [over, setOver] = useState<string | null>(null);
  const timer = useRef<ReturnType<typeof setTimeout>>(undefined);
  const leave = () => {
    clearTimeout(timer.current);
    setOver(null);
  };
  useEffect(() => () => clearTimeout(timer.current), []);
  const hold = (open?: () => void) => {
    clearTimeout(timer.current);
    if (open && mailDrag()?.accountId === accountId) timer.current = setTimeout(open, 700);
  };
  const target = (f: Folder, open?: () => void) => ({
    'data-drop': over === f.path || undefined,
    onDragEnter: () => {
      hold(open);
      setOver(canDrop(accountId, f) ? f.path : null);
    },
    onDragOver: (e: DragEvent) => {
      if (!canDrop(accountId, f)) return;
      e.preventDefault();
      e.dataTransfer.dropEffect = 'move';
    },
    // moving onto the icon or the label inside the row is not leaving it
    onDragLeave: (e: DragEvent) => {
      if (!e.currentTarget.contains(e.relatedTarget as Node | null)) {
        clearTimeout(timer.current);
        setOver((cur) => (cur === f.path ? null : cur));
      }
    },
    onDrop: (e: DragEvent) => {
      const ok = canDrop(accountId, f);
      leave();
      if (!ok) return;
      e.preventDefault();
      // the folder "swallows" the mail
      if (!calm()) e.currentTarget.animate([{ transform: 'scale(1)' }, { transform: 'scale(1.04)' }, { transform: 'scale(1)' }], { duration: 260, easing: 'ease-out' });
      mailDrag()!.drop(f);
    },
  });
  return { target, hold, leave };
}

function AccountNav({ account, showName }: { account: Account; showName: boolean }) {
  const { data: folders = [], isLoading } = useFolders(account.id);
  const params = useParams();
  const [search] = useSearchParams();
  const navigate = useNavigate();
  const qc = useQueryClient();
  const compose = useCompose();
  const active = Number(params.accountId) === account.id ? (params.folder ? decodeURIComponent(params.folder) : undefined) : undefined;
  const { collapsed, toggle } = useAccountCollapsed(account.id, active !== undefined);
  const visible = folders.filter((f) => f.selectable && f.path !== 'Snoozed');
  const unread = visible.reduce((n, f) => n + (f.unread || 0), 0);
  const [collapsedFolders, toggleFolder] = useCollapsedFolders(account.id);
  const rows = folderTree(visible, collapsedFolders, folderLabel, active);
  // Under an account name, folders line up with the name so they read as belonging to it.
  // Otherwise leave room for chevrons only when there are nested folders.
  const baseIndent = showName ? 30 : rows.some((r) => r.hasChildren) ? 26 : 10;

  const accountMenu = useContextMenu();
  const folderMenu = useContextMenu();
  const [ctxFolder, setCtxFolder] = useState<Folder | null>(null);

  const act = useFolderActions(account.id);
  const canWrite = account.can_write !== false;
  const drop = useMailDrop(account.id);

  const openFolder = (f: Folder) => navigate(`/mail/${account.id}/${encodeFolder(f.path)}`);
  const refreshFolders = () => {
    void qc.invalidateQueries({ queryKey: keys.folders(account.id) });
    notifications.show({ message: 'Refreshing folders…', color: 'gray', autoClose: 1500 });
  };
  const copyPath = async (path: string) => {
    try {
      await navigator.clipboard.writeText(path);
      notifications.show({ message: 'Folder path copied', color: 'teal', autoClose: 1500 });
    } catch {
      notifications.show({ message: 'Could not copy', color: 'red', autoClose: 2000 });
    }
  };

  return (
    <Stack gap={2}>
      {showName && (
        <div className="pm-account-head" onContextMenu={accountMenu.open} onDragEnter={() => drop.hold(collapsed ? toggle : undefined)} onDragLeave={drop.leave}>
          <UnstyledButton className="pm-account-toggle" onClick={toggle} aria-expanded={!collapsed} aria-label={collapsed ? 'Expand mailbox' : 'Collapse mailbox'} title={collapsed ? 'Expand' : 'Collapse'}>
            <IconChevronDown size={14} stroke={2} style={{ transform: collapsed ? 'rotate(-90deg)' : undefined, transition: 'transform 150ms' }} />
          </UnstyledButton>
          <UnstyledButton className="pm-account-title" onClick={toggle} aria-expanded={!collapsed}>
            {account.name}
            {account.shared ? <span className="pm-account-shared">Shared</span> : null}
          </UnstyledButton>
          {collapsed && unread > 0 ? <Count>{unread}</Count> : null}
          {canWrite && !collapsed && (
            <button type="button" className="pm-folder-more" onClick={() => act.create()} aria-label={`New folder in ${account.name}`} title="New folder">
              <IconPlus size={14} stroke={2} />
            </button>
          )}
        </div>
      )}
      {!collapsed && isLoading && visible.length === 0 && <div className="pm-inline-loading">Loading folders</div>}
      <ListMotion className="pm-folder-list" list="" ids={collapsed ? '' : rows.map((r) => r.folder.path).join('\n')} resize>
      {!collapsed &&
        rows.map(({ folder: f, depth, hasChildren, expanded, hidden }) => {
          const Icon = folderIcon(f);
          // A collapsed parent shows its subfolders' unread mail too, so nothing goes unseen.
          const count = (f.unread || 0) + hidden.reduce((n, h) => n + (h.unread || 0), 0);
          const indent = baseIndent + depth * 16;
          return (
            <div key={f.path} data-row={f.path} className="pm-folder-row" {...drop.target(f, hasChildren && !expanded ? () => toggleFolder(f.path) : undefined)}>
              <button
                className="pm-navitem"
                data-active={active === f.path && !search.get('to')}
                style={{ paddingLeft: indent }}
                onClick={() => openFolder(f)}
                onContextMenu={(e) => {
                  setCtxFolder(f);
                  folderMenu.open(e);
                }}
                aria-level={depth + 1}
              >
                <Icon size={17} stroke={1.6} />
                <span style={{ overflow: 'hidden', textOverflow: 'ellipsis', whiteSpace: 'nowrap' }}>{folderLabel(f)}</span>
                {count ? <Count>{count}</Count> : null}
              </button>
              <button
                type="button"
                className="pm-folder-more"
                onClick={(e) => {
                  setCtxFolder(f);
                  folderMenu.open(e);
                }}
                aria-label={`Options for ${folderLabel(f)}`}
                title="Options"
              >
                <IconDots size={15} stroke={2} />
              </button>
              {hasChildren && (
                <button
                  type="button"
                  className="pm-folder-toggle"
                  style={{ left: indent - 19 }}
                  onClick={() => toggleFolder(f.path)}
                  aria-expanded={expanded}
                  aria-label={`${expanded ? 'Collapse' : 'Expand'} ${folderLabel(f)}`}
                  title={expanded ? 'Collapse' : 'Expand'}
                >
                  <IconChevronDown size={12} stroke={2.2} style={{ transform: expanded ? undefined : 'rotate(-90deg)', transition: 'transform 150ms' }} />
                </button>
              )}
            </div>
          );
        })}
      </ListMotion>

      <ContextMenu opened={accountMenu.opened} onChange={accountMenu.setOpened} pos={accountMenu.pos} width={220}>
        <Menu.Item
          leftSection={<IconChevronDown size={16} stroke={1.75} style={{ transform: collapsed ? 'rotate(-90deg)' : undefined }} />}
          onClick={() => {
            accountMenu.close();
            toggle();
          }}
        >
          {collapsed ? 'Expand' : 'Collapse'}
        </Menu.Item>
        <Menu.Item
          leftSection={<IconPencilPlus size={16} stroke={1.75} />}
          onClick={() => {
            accountMenu.close();
            compose({ mode: 'new', accountId: account.id });
          }}
        >
          Compose
        </Menu.Item>
        <Menu.Item
          leftSection={<IconRefresh size={16} stroke={1.75} />}
          onClick={() => {
            accountMenu.close();
            refreshFolders();
          }}
        >
          Refresh folders
        </Menu.Item>
        {canWrite && (
          <Menu.Item
            leftSection={<IconFolderPlus size={16} stroke={1.75} />}
            onClick={() => {
              accountMenu.close();
              act.create();
            }}
          >
            New folder…
          </Menu.Item>
        )}
        <Menu.Divider />
        <Menu.Item
          leftSection={<IconSettings size={16} stroke={1.75} />}
          onClick={() => {
            accountMenu.close();
            navigate('/settings/accounts');
          }}
        >
          Account settings
        </Menu.Item>
      </ContextMenu>

      <ContextMenu opened={folderMenu.opened} onChange={folderMenu.setOpened} pos={folderMenu.pos} width={220}>
        <Menu.Item
          leftSection={<IconFolder size={16} stroke={1.75} />}
          onClick={() => {
            if (!ctxFolder) return;
            folderMenu.close();
            openFolder(ctxFolder);
          }}
        >
          Open
        </Menu.Item>
        <Menu.Item
          leftSection={<IconPencilPlus size={16} stroke={1.75} />}
          onClick={() => {
            folderMenu.close();
            compose({ mode: 'new', accountId: account.id });
          }}
        >
          Compose
        </Menu.Item>
        <Menu.Item
          leftSection={<IconRefresh size={16} stroke={1.75} />}
          onClick={() => {
            folderMenu.close();
            refreshFolders();
          }}
        >
          Refresh folders
        </Menu.Item>
        <Menu.Item
          leftSection={<IconCopy size={16} stroke={1.75} />}
          onClick={() => {
            if (!ctxFolder) return;
            folderMenu.close();
            void copyPath(ctxFolder.path);
          }}
        >
          Copy path
        </Menu.Item>
        {canWrite && <Menu.Divider />}
        {ctxFolder && <FolderMenuItems account={account} folder={visible.find((f) => f.path === ctxFolder.path) ?? ctxFolder} onPick={folderMenu.close} />}
        {canWrite && (
          <Menu.Item
            leftSection={<IconPlus size={16} stroke={1.75} />}
            onClick={() => {
              folderMenu.close();
              act.create();
            }}
          >
            New folder…
          </Menu.Item>
        )}
        <Menu.Divider />
        <Menu.Item
          leftSection={<IconSettings size={16} stroke={1.75} />}
          onClick={() => {
            folderMenu.close();
            navigate('/settings/accounts');
          }}
        >
          Account settings
        </Menu.Item>
      </ContextMenu>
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
    if (!(await import('../lib/notes').then((n) => n.safeToClear()))) return;
    if (isDesktopApp) return disconnectServer().catch((e: Error) => notifications.show({ message: e.message }));
    await api.post('/auth/logout').catch(() => {});
    const { clearOffline } = await import('../lib/offline');
    await clearOffline().catch(() => {});
    qc.clear();
    window.location.replace('/');
  };
  return (
    <Menu position="top-start" width={232}>
      <Menu.Target>
        <UnstyledButton className="pm-navitem pm-navitem-user">
          <SelfAvatar name={me?.name} version={me?.avatar} size={28} plain />
          <span style={{ minWidth: 0 }}>
            <Text fz={13} fw={600} c="var(--pm-text)" truncate lh={1.2}>
              {me?.name}
            </Text>
            <Text fz={11} c="dimmed" truncate lh={1.2}>
              {isLocalApp ? 'On this computer' : me?.email}
            </Text>
          </span>
        </UnstyledButton>
      </Menu.Target>
      <Menu.Dropdown>
        <Menu.Item leftSection={<IconSettings size={16} />} onClick={() => navigate('/settings')}>
          Settings
        </Menu.Item>
        {(me?.is_admin || !!me?.permissions?.length) && (
          <Menu.Item leftSection={<IconShieldLock size={16} />} onClick={() => navigate('/admin')}>
            Admin
          </Menu.Item>
        )}
        <Menu.Item leftSection={scheme === 'dark' ? <IconSun size={16} /> : <IconMoon size={16} />} onClick={() => setColorScheme(scheme === 'dark' ? 'light' : 'dark')}>
          {scheme === 'dark' ? 'Light mode' : 'Dark mode'}
        </Menu.Item>
        {!isLocalApp && (
          <>
            <Menu.Divider />
            <Menu.Item leftSection={<IconLogout size={16} />} onClick={logout}>
              Sign out
            </Menu.Item>
          </>
        )}
      </Menu.Dropdown>
    </Menu>
  );
}

/** Desktop app with a server: goes between its mailboxes and those on this computer. */
function PlaceSwitch() {
  const { data } = useQuery({ queryKey: ['desktop'], queryFn: getDesktop, enabled: isDesktopApp });
  if (!data?.server) return null;
  return (
    <SegmentedControl
      fullWidth
      size="xs"
      mb={8}
      aria-label="Mailboxes to show"
      value={appServer ? 'server' : 'local'}
      onChange={(v) => showPlace(v === 'local').catch((e: Error) => notifications.show({ message: e.message }))}
      data={[
        { value: 'server', label: data.server.name },
        { value: 'local', label: 'This computer' },
      ]}
    />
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
  const { width, onResizePointerDown, onResizeDoubleClick } = useSidebarWidth();
  const { accountId: inAccount, folder: inFolder } = useParams();
  // opening a message changes the address, not the highlighted entry
  const nav = useGlidingHighlight(inFolder ? `${inAccount}/${inFolder}/${currentTo ?? ''}` : location.pathname.split('/')[1]);

  return (
    <nav ref={nav} className="pm-sidebar" aria-label="Main" style={{ width }}>
      <div
        className="pm-sidebar-resize"
        role="separator"
        aria-orientation="vertical"
        aria-label="Resize sidebar"
        aria-valuemin={SIDEBAR_WIDTH_MIN}
        aria-valuemax={SIDEBAR_WIDTH_MAX}
        aria-valuenow={width}
        onPointerDown={onResizePointerDown}
        onDoubleClick={onResizeDoubleClick}
      />
      <div className="pm-sidebar-brand">
        <Logo size={22} />
        <button type="button" className="pm-sidebar-compose-icon" onClick={() => compose({ mode: 'new', accountId })} aria-label="Compose" title="Compose">
          <IconPencilPlus size={19} stroke={1.7} />
        </button>
      </div>
      <Box className="pm-scroll" style={{ flex: 1, minHeight: 0, margin: '0 -2px', padding: '0 2px' }}>
        <PlaceSwitch />
        <Stack gap={1} mb={accounts.length > 1 ? 6 : 0}>
          {accounts.length > 1 && (
            <button className="pm-navitem" data-active={location.pathname.startsWith('/mail/all')} onClick={() => navigate('/mail/all/INBOX')}>
              <IconInbox size={17} stroke={1.6} />
              All inboxes
            </button>
          )}
        </Stack>
        <Stack gap={2}>
          {accounts.map((a) => (
            <AccountNav key={a.id} account={a} showName={accounts.length > 1} />
          ))}
        </Stack>
        <Stack gap={1} className="pm-sidebar-tools">
          <button className="pm-navitem" data-active={location.pathname.startsWith('/assistant')} onClick={() => navigate('/assistant')}>
            <IconSparkles size={17} stroke={1.6} />
            Assistant
          </button>
          <button className="pm-navitem" data-active={location.pathname === '/calendar'} onClick={() => navigate('/calendar')}>
            <IconCalendar size={17} stroke={1.6} />
            Calendar
          </button>
          <button className="pm-navitem" data-active={location.pathname === '/contacts'} onClick={() => navigate('/contacts')}>
            <IconAddressBook size={17} stroke={1.6} />
            Contacts
          </button>
          <button className="pm-navitem" data-active={location.pathname === '/tasks'} onClick={() => navigate('/tasks')}>
            <IconChecklist size={17} stroke={1.6} />
            Tasks
          </button>
          <button className="pm-navitem" data-active={location.pathname.startsWith('/notes')} onClick={() => navigate('/notes')}>
            <IconNotebook size={17} stroke={1.6} />
            Notes
          </button>
          <button className="pm-navitem" data-active={location.pathname === '/memos'} onClick={() => navigate('/memos')}>
            <IconNotes size={17} stroke={1.6} />
            Memos
          </button>
          <button className="pm-navitem" data-active={location.pathname === '/newsletters'} onClick={() => navigate('/newsletters')}>
            <IconNews size={17} stroke={1.6} />
            Newsletters
          </button>
          <button className="pm-navitem" data-active={location.pathname === '/outbox'} onClick={() => navigate('/outbox')}>
            <IconClock size={17} stroke={1.6} />
            Scheduled
            {outbox.length ? <Count>{outbox.length}</Count> : null}
          </button>
          <button className="pm-navitem" data-active={location.pathname === '/snoozed'} onClick={() => navigate('/snoozed')}>
            <IconAlarm size={17} stroke={1.6} />
            Snoozed
            {snoozed.length ? <Count>{snoozed.length}</Count> : null}
          </button>
        </Stack>
        {addresses.length > 0 && (
          <Stack gap={1} mt={4}>
            <div className="pm-sidebar-section">Addresses</div>
            {addresses.map((i) => (
              <button
                key={i.id}
                className="pm-navitem"
                data-active={currentTo === i.email}
                onClick={() => navigate(`/mail/${i.account_id}/INBOX?to=${encodeURIComponent(i.email)}`)}
              >
                <IdentityMark identity={i} address={i.email.replaceAll('*', 'x')} size={18} />
                <span style={{ overflow: 'hidden', textOverflow: 'ellipsis', whiteSpace: 'nowrap' }}>{i.email}</span>
              </button>
            ))}
            <button className="pm-navitem" onClick={() => navigate('/settings/identities')}>
              <IconPlus size={17} stroke={1.6} />
              Add address
            </button>
          </Stack>
        )}
      </Box>
      <Stack gap={4} pt={8}>
        <SyncStatus accounts={accounts} />
        <PushCard compact />
        <button className="pm-navitem" data-active={location.pathname.startsWith('/settings')} onClick={() => navigate('/settings')}>
          <IconSettings size={17} stroke={1.6} />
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
  const accountId = useCurrentAccountId();
  const compose = useCompose();
  const path = location.pathname;
  const onMail = path.startsWith('/mail');
  const params = useParams();
  // stay in the mailbox you are looking at, including "All inboxes"
  const box = onMail && params.accountId ? params.accountId : accountId;
  const base = box ? `/mail/${box}/INBOX` : '/';
  const inInbox = decodeURIComponent(params.folder || '').toUpperCase() === 'INBOX';
  const tabs = [
    { key: 'mail', label: 'Mail', icon: IconMail, active: onMail, go: () => (onMail && inInbox && !location.search ? window.dispatchEvent(new Event('pm-scroll-top')) : navigate(base)) },
    { key: 'calendar', label: 'Calendar', icon: IconCalendar, active: path.startsWith('/calendar'), go: () => navigate('/calendar') },
    { key: 'contacts', label: 'Contacts', icon: IconAddressBook, active: path.startsWith('/contacts'), go: () => navigate('/contacts') },
    { key: 'tasks', label: 'Tasks', icon: IconChecklist, active: path.startsWith('/tasks'), go: () => navigate('/tasks') },
    { key: 'notes', label: 'Notes', icon: IconNotebook, active: path.startsWith('/notes'), go: () => navigate('/notes') },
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
      <button type="button" className="pm-tab pm-write-tab" onClick={() => compose({ mode: 'new', accountId })}>
        <IconPlus size={22} stroke={2} />
        Compose
      </button>
    </nav>
  );
}

/** Phone top bar: avatar (profile) · search pill · mailbox picker. */
export function TopBar({ onFolders, searchMode }: { onFolders?: () => void; searchMode?: boolean }) {
  const { data: me } = useMe();
  const navigate = useNavigate();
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
      {searching ? (
        <label className="pm-glass-btn pm-searchpill">
          <IconSearch size={22} aria-hidden />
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
        </label>
      ) : (
        <button type="button" className="pm-glass-btn pm-searchpill" onClick={() => setSearching(true)} aria-label="Search mail">
          <IconSearch size={22} aria-hidden /> Search
        </button>
      )}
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
        </>
      )}
    </div>
  );
}

const PROMO_KEY = LOCAL.promoDismissed;

/** Dismissible card: notifications, iOS home screen, or browser “Install app” (PWA). */
export function PromoCard() {
  const { state, refresh } = usePushState();
  const { data: prefs } = usePrefs();
  const savePrefs = useSavePrefs();
  const [localDismissed, setDismissed] = useState(() => {
    try {
      return localStorage.getItem(PROMO_KEY) === '1';
    } catch {
      return false;
    }
  });
  const [installEvt, setInstallEvt] = useState<{ prompt: () => Promise<void> } | null>(null);
  const dismissed = localDismissed || !!prefs?.dismissed?.includes(DISMISS.promo);
  const [busy, setBusy] = useState(false);
  const standalone = typeof window !== 'undefined' && (window.matchMedia('(display-mode: standalone)').matches || (navigator as Navigator & { standalone?: boolean }).standalone);

  useEffect(() => {
    const onBip = (e: Event) => {
      e.preventDefault();
      const ev = e as Event & { prompt: () => Promise<void> };
      setInstallEvt({ prompt: () => ev.prompt() });
    };
    window.addEventListener('beforeinstallprompt', onBip);
    return () => window.removeEventListener('beforeinstallprompt', onBip);
  }, []);

  if (dismissed) return null;
  const ios = state === 'ios-needs-install';
  const showPush = state === 'off';
  const showInstall = !standalone && (!!installEvt || ios);
  if (!showPush && !showInstall) return null;

  const close = () => {
    setDismissed(true);
    writeLocal(PROMO_KEY, '1');
    const list = new Set(prefs?.dismissed ?? []);
    list.add(DISMISS.promo);
    void savePrefs({ dismissed: [...list] }).catch(() => {});
  };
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
  const install = async () => {
    if (!installEvt) return;
    setBusy(true);
    try {
      await installEvt.prompt();
      setInstallEvt(null);
      close();
    } finally {
      setBusy(false);
    }
  };
  return (
    <div className="pm-promo pm-rise">
      <span className="pm-promo-art" aria-hidden>
        {ios || installEvt ? <IconShare2 size={20} stroke={1.75} /> : <IconBell size={20} stroke={1.75} />}
      </span>
      <div style={{ flex: 1, minWidth: 0 }}>
        <Text fz={15} fw={600} lh="20px" truncate>
          {ios ? 'Add to Home Screen' : installEvt ? 'Install app' : 'Get notified'}
        </Text>
        <Text fz={13} c="dimmed" lh="18px" truncate>
          {ios ? 'Share → Add to Home Screen' : installEvt ? 'Install as a PWA on this device' : 'New mail on this device'}
        </Text>
      </div>
      {installEvt && !ios ? (
        <Button size="xs" radius="xl" loading={busy} onClick={install}>
          Install
        </Button>
      ) : showPush ? (
        <Button size="xs" radius="xl" loading={busy} onClick={turnOn}>
          Turn on
        </Button>
      ) : null}
      <button className="pm-promo-close" onClick={close} aria-label="Dismiss">
        <IconX size={16} />
      </button>
    </div>
  );
}

// ---------------------------------------------------------------- frames

/** Page frame for non-mail pages: sidebar on desktop, tab bar on phones. */
/** One-line status when the network is down or mail is served from the sealed device cache. */
export function OfflineBanner({ context = 'mail' }: { context?: 'mail' | 'admin' }) {
  const [status, setStatus] = useState<OfflineStatus>(() => getOfflineStatus());
  useEffect(() => subscribeOfflineStatus(setStatus), []);
  // The copy on this device is painted first every time; only say so when fresh mail takes long.
  const cachedOnly = status.online && status.fromCache;
  const [slow, setSlow] = useState(false);
  useEffect(() => {
    setSlow(false);
    if (!cachedOnly) return;
    const t = setTimeout(() => setSlow(true), 3000);
    return () => clearTimeout(t);
  }, [cachedOnly]);
  if (status.online && (context === 'admin' || !cachedOnly || !slow)) return null;
  const label = context === 'admin' ? 'Offline · reconnect to manage this server' : !status.online ? (status.fromCache ? 'Offline · cached' : 'Offline') : 'Showing cached mail';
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
      <div className="pm-desktop-shell">
        <Sidebar />
        <main className="pm-scroll pm-mail-main" style={{ flex: 1, minWidth: 0 }}>
          <OfflineBanner />
          <div className="pm-settings-pane" style={{ minHeight: '100%' }}>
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

// ------------------------------------------------------ account switcher (phone)

/** One tap between accounts, above the phone message list. */
export function AccountSwitcher() {
  const { data: accounts = [] } = useAccounts();
  const params = useParams();
  const ref = useRef<HTMLDivElement>(null);
  const current = params.accountId;
  useEffect(() => {
    const on = ref.current?.querySelector<HTMLElement>('[aria-current]');
    const row = ref.current;
    if (!on || !row) return;
    // only move when the active one is not fully visible
    const [o, r] = [on.getBoundingClientRect(), row.getBoundingClientRect()];
    if (o.right > r.right - 16) row.scrollLeft += o.right - r.right + 16;
    else if (o.left < r.left + 16) row.scrollLeft += o.left - r.left - 16;
  }, [current, accounts.length]);
  if (accounts.length < 2) return null;
  return (
    <div ref={ref} className="pm-accounts pm-hscroll" role="navigation" aria-label="Accounts">
      <AccountPill to="all" label="All inboxes" active={current === 'all'} />
      {accounts.map((a) => (
        <AccountPill key={a.id} to={String(a.id)} label={a.name} active={current === String(a.id)} accountId={a.id} />
      ))}
    </div>
  );
}

function AccountPill({ to, label, active, accountId }: { to: string; label: string; active: boolean; accountId?: number }) {
  const navigate = useNavigate();
  const { data: folders = [] } = useFolders(accountId);
  const unread = folders.find((f) => f.special === 'inbox' || f.path.toUpperCase() === 'INBOX')?.unread ?? 0;
  return (
    <button type="button" className="pm-account-pill" data-active={active || undefined} aria-current={active ? 'true' : undefined} onClick={() => navigate(`/mail/${to}/INBOX`)}>
      <span>{label}</span>
      {unread > 0 && <span className="pm-num">{unread > 999 ? '999+' : unread}</span>}
    </button>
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
          <ListRow icon={<IconClock size={18} stroke={1.75} />} title="Scheduled" chevron={false} right={outbox.length ? <Count>{outbox.length}</Count> : undefined} onClick={() => go('/outbox')} />
          <ListRow icon={<IconAlarm size={18} stroke={1.75} />} title="Snoozed" chevron={false} right={snoozed.length ? <Count>{snoozed.length}</Count> : undefined} onClick={() => go('/snoozed')} />
        </div>
        {accounts.map((a) => (
          <FolderGroup key={a.id} account={a} showName={accounts.length > 1} onPick={onClose} />
        ))}
        <div className="pm-card pm-group" style={{ background: 'var(--pm-sunken)', boxShadow: 'none' }}>
          <ListRow icon={<IconSparkles size={18} stroke={1.75} />} title="Assistant" chevron={false} onClick={() => go('/assistant')} />
          <ListRow icon={<IconNews size={18} stroke={1.75} />} title="Newsletters" chevron={false} onClick={() => go('/newsletters')} />
          <ListRow icon={<IconAt size={18} stroke={1.75} />} title="Addresses" chevron={false} onClick={() => go('/addresses')} />
          <ListRow icon={<IconNotes size={18} stroke={1.75} />} title="Memos" chevron={false} onClick={() => go('/memos')} />
        </div>
      </Stack>
    </Sheet>
  );
}

function FolderGroup({ account, showName, onPick }: { account: Account; showName: boolean; onPick: () => void }) {
  const { data: folders = [] } = useFolders(account.id);
  const navigate = useNavigate();
  const params = useParams();
  const active = Number(params.accountId) === account.id ? decodeURIComponent(params.folder || '') : '';
  const { collapsed, toggle } = useAccountCollapsed(account.id, !!active);
  const act = useFolderActions(account.id);
  const canWrite = account.can_write !== false;
  const visible = folders.filter((f) => f.selectable && f.path !== 'Snoozed');
  const unread = visible.reduce((n, f) => n + (f.unread || 0), 0);
  return (
    <div>
      {showName && (
        <div className="pm-account-head" style={{ paddingInline: 4, marginBottom: 8 }}>
          <UnstyledButton className="pm-account-toggle" onClick={toggle} aria-expanded={!collapsed} aria-label={collapsed ? 'Expand mailbox' : 'Collapse mailbox'}>
            <IconChevronDown size={14} stroke={2} style={{ transform: collapsed ? 'rotate(-90deg)' : undefined, transition: 'transform 150ms' }} />
          </UnstyledButton>
          <UnstyledButton className="pm-account-title" onClick={toggle} aria-expanded={!collapsed}>
            {account.name}
            {account.shared ? <span className="pm-account-shared">Shared</span> : null}
          </UnstyledButton>
          {collapsed && unread > 0 ? <Count>{unread}</Count> : null}
        </div>
      )}
      {!collapsed && (
        <div className="pm-card pm-group" style={{ background: 'var(--pm-sunken)', boxShadow: 'none' }}>
          {folderTree(visible, new Set(), folderLabel, active).map(({ folder: f, depth }) => {
            const Icon = folderIcon(f);
            return (
              <div key={f.path} className="pm-sheet-folder" style={depth ? { paddingLeft: depth * 18 } : undefined}>
                <ListRow
                  icon={<Icon size={18} stroke={1.75} />}
                  title={folderLabel(f)}
                  active={active === f.path}
                  chevron={false}
                  right={f.unread ? <Count>{f.unread}</Count> : undefined}
                  onClick={() => {
                    navigate(`/mail/${account.id}/${encodeFolder(f.path)}`);
                    onPick();
                  }}
                />
                {canWrite && (
                  <Menu position="bottom-end" width={220} withinPortal>
                    <Menu.Target>
                      <button type="button" className="pm-sheet-more" aria-label={`Options for ${folderLabel(f)}`}>
                        <IconDots size={18} stroke={2} />
                      </button>
                    </Menu.Target>
                    <Menu.Dropdown>
                      <FolderMenuItems account={account} folder={f} onPick={onPick} />
                    </Menu.Dropdown>
                  </Menu>
                )}
              </div>
            );
          })}
          {canWrite && (
            <ListRow
              icon={<IconFolderPlus size={18} stroke={1.75} />}
              title="New folder"
              chevron={false}
              onClick={() => {
                onPick();
                act.create();
              }}
            />
          )}
        </div>
      )}
    </div>
  );
}

/** True when the installed PWA is using Window Controls Overlay (custom title bar). */
export function useWindowControlsOverlay() {
  const [visible, setVisible] = useState(() => {
    try {
      return !!(navigator as Navigator & { windowControlsOverlay?: { visible?: boolean } }).windowControlsOverlay?.visible;
    } catch {
      return false;
    }
  });
  useEffect(() => {
    const wco = (navigator as Navigator & { windowControlsOverlay?: EventTarget & { visible?: boolean } }).windowControlsOverlay;
    if (!wco) return;
    const sync = () => {
      const on = !!wco.visible;
      setVisible(on);
      document.documentElement.classList.toggle('pm-wco', on);
    };
    sync();
    wco.addEventListener('geometrychange', sync);
    return () => {
      wco.removeEventListener('geometrychange', sync);
      document.documentElement.classList.remove('pm-wco');
    };
  }, []);
  return visible;
}

/**
 * Drag hit-target for Window Controls Overlay.
 * Brand/chrome live in the sidebar/panes (painted into the title-bar band) so the window
 * doesn't get a dead separate strip.
 */
export function TitleBar() {
  const visible = useWindowControlsOverlay();
  if (!visible) return null;
  return <div className="pm-titlebar" aria-hidden />;
}

/** Keeps the browser's theme-color in sync with the canvas so the phone status bar matches. */
export function ThemeColorSync() {
  const scheme = useComputedColorScheme('dark');
  const wco = useWindowControlsOverlay();
  useEffect(() => {
    const color = scheme === 'dark' ? '#1c1c1e' : '#f2f2f7';
    document.querySelector('meta[name="theme-color"]')?.setAttribute('content', color);
    document.documentElement.style.background = color;
    // Accent hues differ for light/dark: re-apply from the cached look.
    applyLook({});
  }, [scheme, wco]);
  return null;
}
