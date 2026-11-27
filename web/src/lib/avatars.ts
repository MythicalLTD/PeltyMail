// Sender pictures come from /api/avatar (your own uploads first, then Gravatar / Libravatar /
// company icons fetched by the server). Misses are remembered so we don't ask twice.

const missing = new Set<string>();
const KEY = 'pm-avatar-bust';
/** Bump when the server's picture sources change, so browsers drop cached misses. */
const SOURCES = 2;
let bust = Number(localStorage.getItem(KEY) || '0');
const listeners = new Set<() => void>();

export function avatarUrl(email: string): string | null {
  const e = email.trim().toLowerCase();
  if (!e.includes('@') || missing.has(e)) return null;
  return `/api/avatar?e=${encodeURIComponent(e)}&s=${SOURCES}${bust ? `&v=${bust}` : ''}`;
}

export function markMissing(email: string) {
  missing.add(email.trim().toLowerCase());
}

/** Call after uploading or removing a picture so every avatar reloads. */
export function bumpAvatars() {
  bust = Date.now();
  missing.clear();
  try {
    localStorage.setItem(KEY, String(bust));
  } catch {
    /* private mode */
  }
  listeners.forEach((l) => l());
}

export function onAvatarsChanged(fn: () => void) {
  listeners.add(fn);
  return () => listeners.delete(fn);
}
