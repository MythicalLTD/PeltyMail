import { useSyncExternalStore } from 'react';
import { IconCloudDownload, IconRefresh, IconSend } from '@tabler/icons-react';
import { getOutboxActivity, getSyncActivity, subscribeOutboxActivity, subscribeSyncActivity } from '../lib/offline';
import { getServerSync, subscribeServerSync } from '../lib/syncProgress';
import type { Account } from '../lib/api';

interface Line {
  key: string;
  icon: 'sync' | 'download' | 'outbox';
  label: string;
  detail: string;
  done: number;
  total: number;
  indeterminate: boolean;
}

/** Last path segment of an IMAP folder, e.g. "[Gmail]/Sent Mail" → "Sent Mail". */
function folderName(path: string): string {
  if (!path || path.toUpperCase() === 'INBOX') return 'Inbox';
  const parts = path.split(/[/.]/);
  return parts[parts.length - 1] || path;
}

/**
 * Thunderbird-style activity panel. Shows the server syncing a mailbox
 * ("Syncing 4,200 of 13,207"), and this device's offline download. Hidden when idle.
 */
export function SyncStatus({ accounts }: { accounts: Account[] }) {
  const server = useSyncExternalStore(subscribeServerSync, getServerSync, getServerSync);
  const offline = useSyncExternalStore(subscribeSyncActivity, getSyncActivity, getSyncActivity);
  const outbox = useSyncExternalStore(subscribeOutboxActivity, getOutboxActivity, getOutboxActivity);
  const email = (id: number) => accounts.find((a) => a.id === id)?.email ?? 'mailbox';

  const lines: Line[] = server.map((s) => ({
    key: `s${s.account_id}`,
    icon: 'sync',
    label: `Syncing ${s.done.toLocaleString()} of ${s.total.toLocaleString()}`,
    detail: `${email(s.account_id)} · ${folderName(s.folder)}`,
    done: s.done,
    total: s.total,
    indeterminate: false,
  }));
  if (offline) {
    const lists = offline.phase === 'lists';
    lines.push({
      key: 'offline',
      icon: 'download',
      label: lists ? 'Preparing offline copy…' : `Saving offline ${offline.done.toLocaleString()} of ${offline.total.toLocaleString()}`,
      detail: email(offline.accountId),
      done: offline.done,
      total: offline.total,
      indeterminate: lists,
    });
  }
  if (outbox) {
    const base = outbox.label || 'Sending queued mail';
    lines.push({
      key: 'outbox',
      icon: 'outbox',
      label: `${base} ${outbox.done.toLocaleString()} of ${outbox.total.toLocaleString()}`,
      detail: outbox.label ? 'Mail merge' : 'Offline compose',
      done: outbox.done,
      total: outbox.total,
      indeterminate: outbox.total === 0,
    });
  }
  if (!lines.length) return null;

  return (
    <div className="pm-sync" role="status" aria-live="polite">
      {lines.map((l) => {
        const pct = l.total > 0 ? Math.min(100, Math.floor((l.done / l.total) * 100)) : 0;
        const Icon = l.icon === 'sync' ? IconRefresh : l.icon === 'outbox' ? IconSend : IconCloudDownload;
        return (
          <div key={l.key} className="pm-sync-item">
            <div className="pm-sync-row">
              <Icon size={14} stroke={1.8} className="pm-sync-icon" data-spin={l.icon === 'sync' || undefined} />
              <span className="pm-sync-label pm-num">{l.label}</span>
              {!l.indeterminate && <span className="pm-sync-pct pm-num">{pct}%</span>}
            </div>
            <div className="pm-sync-account">{l.detail}</div>
            <div
              className="pm-sync-bar"
              data-indeterminate={l.indeterminate || undefined}
              role="progressbar"
              aria-label={l.label}
              aria-valuemin={0}
              aria-valuemax={l.total}
              aria-valuenow={l.indeterminate ? undefined : l.done}
            >
              <span style={l.indeterminate ? undefined : { width: `${pct}%` }} />
            </div>
          </div>
        );
      })}
    </div>
  );
}
