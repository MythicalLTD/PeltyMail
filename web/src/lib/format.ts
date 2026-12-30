import dayjs from 'dayjs';
import relativeTime from 'dayjs/plugin/relativeTime';
import type { Addr } from './api';

dayjs.extend(relativeTime);

export function listDate(ts: number): string {
  if (!ts) return '';
  const d = dayjs.unix(ts);
  const now = dayjs();
  if (d.isSame(now, 'day')) return d.format('HH:mm');
  if (d.isAfter(now.subtract(6, 'day'))) return d.format('ddd');
  if (d.isSame(now, 'year')) return d.format('D MMM');
  return d.format('DD.MM.YY');
}

export function fullDate(ts: number): string {
  return ts ? dayjs.unix(ts).format('ddd, D MMM YYYY · HH:mm') : '';
}

export function fromRelative(ts: number): string {
  return ts ? dayjs.unix(ts).fromNow() : '';
}

export function addrLabel(a: Addr | null | undefined): string {
  if (!a) return 'Unknown';
  return a.name || a.address;
}

export function addrFull(a: Addr): string {
  return a.name ? `${a.name} <${a.address}>` : a.address;
}

export function initials(a: Addr | null | undefined): string {
  const src = (a?.name || a?.address || '?').replace(/["']/g, '').trim();
  const parts = src.split(/[\s@._-]+/).filter(Boolean);
  if (parts.length === 0) return '?';
  if (parts.length === 1) return parts[0].slice(0, 2).toUpperCase();
  return (parts[0][0] + parts[1][0]).toUpperCase();
}

const AVATAR_COLORS = ['violet', 'grape', 'indigo', 'blue', 'cyan', 'teal', 'green', 'lime', 'orange', 'pink', 'red'];

export function colorFor(s: string): string {
  let h = 0;
  for (let i = 0; i < s.length; i++) h = (h * 31 + s.charCodeAt(i)) >>> 0;
  return AVATAR_COLORS[h % AVATAR_COLORS.length];
}

export function humanSize(bytes: number): string {
  if (bytes < 1024) return `${bytes} B`;
  if (bytes < 1024 * 1024) return `${(bytes / 1024).toFixed(0)} KB`;
  return `${(bytes / 1024 / 1024).toFixed(1)} MB`;
}

export const IDENTITY_COLORS = ['violet', 'grape', 'pink', 'red', 'orange', 'yellow', 'lime', 'green', 'teal', 'cyan', 'blue', 'indigo'];

export function encodeFolder(path: string) {
  return encodeURIComponent(path);
}

/** Escapes text so it can be embedded in HTML (used when quoting replies). */
export function escapeHtml(s: string): string {
  return s.replace(/[&<>"']/g, (c) => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;', "'": '&#39;' })[c]!);
}

/** Very small HTML -> text conversion for the plain-text alternative part. */
export function htmlToText(html: string): string {
  const doc = new DOMParser().parseFromString(html, 'text/html');
  doc.querySelectorAll('br').forEach((b) => b.replaceWith('\n'));
  doc.querySelectorAll('p, div, li, h1, h2, h3, h4, blockquote').forEach((el) => el.append('\n'));
  doc.querySelectorAll('a[href]').forEach((a) => {
    const href = a.getAttribute('href');
    if (href && href !== a.textContent && !href.startsWith('mailto:')) a.append(` (${href})`);
  });
  doc.querySelectorAll('tr').forEach((r) => {
    // cells of one row stay on one line; a single cell is only layout
    if (r.cells.length > 1 && !r.querySelector('table')) r.textContent = [...r.cells].map((c) => c.textContent?.trim().replace(/\s*\n\s*/g, ' ')).join('\t');
    r.append('\n');
  });
  doc.querySelectorAll('blockquote').forEach((q) => {
    q.textContent = (q.textContent || '')
      .split('\n')
      .map((l) => (l ? `> ${l}` : '>'))
      .join('\n');
  });
  return (doc.body.textContent || '').replace(/\n{3,}/g, '\n\n').trim();
}
