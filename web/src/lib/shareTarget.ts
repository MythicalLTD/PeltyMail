//! Pending Web Share Target payload (written by the service worker, consumed once by Compose).

const CACHE = 'peltymail-share-v1';
const KEY = '/__pending_share';

export interface SharedFile {
  filename: string;
  content_type: string;
  data: string; // base64
  size: number;
}

export interface PendingShare {
  title: string;
  text: string;
  url: string;
  files: SharedFile[];
}

/** Read and clear a share payload left by the service worker. */
export async function takePendingShare(): Promise<PendingShare | null> {
  if (!('caches' in window)) return null;
  try {
    const cache = await caches.open(CACHE);
    const res = await cache.match(KEY);
    if (!res) return null;
    await cache.delete(KEY);
    return (await res.json()) as PendingShare;
  } catch {
    return null;
  }
}

/** Build compose subject/body from a share payload. */
export function shareToCompose(share: PendingShare): { subject: string; bodyText: string } {
  const subject = (share.title || '').trim();
  const parts: string[] = [];
  if (share.text?.trim()) parts.push(share.text.trim());
  if (share.url?.trim() && !parts.some((p) => p.includes(share.url))) parts.push(share.url.trim());
  return { subject, bodyText: parts.join('\n\n') };
}
