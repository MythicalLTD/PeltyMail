import { api } from './api';

/** Set by the desktop app before the page loads; missing in a browser. */
const info = (window as { __PELTYMAIL_DESKTOP__?: { os: 'macos' | 'windows' | 'linux' } }).__PELTYMAIL_DESKTOP__;
export const isDesktopApp = !!info;
if (info) document.documentElement.dataset.desktop = info.os;

export const autostartLabel = info?.os === 'macos' ? 'Open at login' : info?.os === 'windows' ? 'Start with Windows' : 'Start when you log in';

export interface DesktopPrefs {
  keep_running: boolean;
  start_hidden: boolean;
  preview: boolean;
  sound: boolean;
  badge: boolean;
  /** minutes, 0 = never */
  lock_after: number;
}
export interface DesktopSettings {
  notifications: boolean;
  autostart: boolean;
  pin: boolean;
  prefs: DesktopPrefs;
  version: string;
}
export const getDesktop = () => api.get<DesktopSettings>('/desktop');
export const saveDesktop = (s: { notifications?: boolean; autostart?: boolean; prefs?: Partial<DesktopPrefs> }) => api.put<DesktopSettings>('/desktop', s);
export const setPin = (s: { current?: string; pin?: string; page: string }) => api.post('/desktop/pin', s);
export const lockNow = () => api.post('/desktop/lock');
