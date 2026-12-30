import { api } from './api';

/** Set by the desktop app before the page loads; missing in a browser. */
const info = (window as { __PELTYMAIL_DESKTOP__?: { os: 'macos' | 'windows' | 'linux'; server?: string | null; private?: boolean } }).__PELTYMAIL_DESKTOP__;
export const isDesktopApp = !!info;
/** Address of the PeltyMail server the app is connected to. */
export const appServer = info?.server || null;
/** The app with its own mailboxes: one local user, no sign-in. */
export const isLocalApp = isDesktopApp && !appServer;
if (info) document.documentElement.dataset.desktop = info.os;

export const autostartLabel = info?.os === 'macos' ? 'Open at login' : info?.os === 'windows' ? 'Start with Windows' : 'Start when you log in';

const mac = info?.os === 'macos';
export const shortcuts = [
  { value: '', label: 'Off' },
  { value: 'CmdOrCtrl+Shift+M', label: mac ? '⇧⌘M' : 'Ctrl+Shift+M' },
  { value: 'CmdOrCtrl+Alt+M', label: mac ? '⌥⌘M' : 'Ctrl+Alt+M' },
  { value: 'CmdOrCtrl+Alt+N', label: mac ? '⌥⌘N' : 'Ctrl+Alt+N' },
  { value: 'Alt+Shift+M', label: mac ? '⌥⇧M' : 'Alt+Shift+M' },
];
/** There is a PIN: the window keeps nothing on disk, the app's encrypted database does. */
export const isPrivateApp = !!info?.private;
export const isLinux = info?.os === 'linux';

export interface DesktopPrefs {
  keep_running: boolean;
  start_hidden: boolean;
  preview: boolean;
  sound: boolean;
  /** keys that open a new message from anywhere, '' for none */
  compose_shortcut: string;
  badge: boolean;
  quiet: boolean;
  /** minutes after midnight */
  quiet_from: number;
  quiet_to: number;
  quiet_weekend: boolean;
  quiet_important: boolean;
  only_important: boolean;
  auto_update: boolean;
  /** minutes, 0 = never */
  lock_after: number;
}
export interface DesktopSettings {
  notifications: boolean;
  autostart: boolean;
  pin: boolean;
  prefs: DesktopPrefs;
  /** addresses, or @domains */
  important: string[];
  server: { url: string; name: string; email: string } | null;
  /** null: cannot be known */
  mail_app: boolean | null;
  version: string;
}
export const getDesktop = () => api.get<DesktopSettings>('/desktop');
export const saveDesktop = (s: { notifications?: boolean; autostart?: boolean; important?: string[]; prefs?: Partial<DesktopPrefs> }) => api.put<DesktopSettings>('/desktop', s);
export const setPin = (s: { current?: string; pin?: string; page: string }) => api.post('/desktop/pin', s);
export const lockNow = () => api.post('/desktop/lock');

/** Opens the browser to sign in to a PeltyMail server. The window changes by itself afterwards. */
export const connectServer = (url: string) => api.post('/desktop/server', { url });
export const makeMailApp = () => api.post('/desktop/mail-app');
/** Shows the mailboxes on this computer or those of the server. The window opens again. */
export async function showPlace(local: boolean) {
  if (!(await import('./notes').then((n) => n.safeToLeave()))) return;
  await api.post('/desktop/view', { local });
}
/** Signs out of the server and goes back to the mailboxes on this computer. */
export async function disconnectServer() {
  const { clearOffline } = await import('./offline');
  await clearOffline().catch(() => {});
  await api.del('/desktop/server');
}

export interface AppUpdate {
  phase: 'off' | 'idle' | 'checking' | 'downloading' | 'ready' | 'manual' | 'installing';
  current: string;
  version: string | null;
  progress: number | null;
  error: string | null;
  checked: number | null;
  page: string;
}
export const getUpdate = () => api.get<AppUpdate>('/desktop/update');
export const checkUpdate = () => api.post<AppUpdate>('/desktop/update');
export const installUpdate = () => api.post('/desktop/update/install');

/** "0.2.0-nightly.202612290919" is hard to read: "Nightly, 29 Dec 2026, 09:19" (UTC in the version). */
export function versionLabel(v: string): string {
  const m = v.match(/-nightly\.(\d{4})(\d\d)(\d\d)(\d\d)(\d\d)$/);
  if (!m) return `PeltyMail ${v}`;
  const [y, mo, d, h, mi] = m.slice(1).map(Number) as [number, number, number, number, number];
  return `Nightly, ${new Date(Date.UTC(y, mo - 1, d, h, mi)).toLocaleString(undefined, { day: 'numeric', month: 'short', year: 'numeric', hour: '2-digit', minute: '2-digit' })}`;
}
