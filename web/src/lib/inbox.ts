import type { Prefs, Summary } from './api';

export type Category = 'people' | 'newsletters' | 'receipts' | 'notifications';
export const CATEGORIES: { id: Category; label: string }[] = [
  { id: 'people', label: 'People' },
  { id: 'newsletters', label: 'Newsletters' },
  { id: 'receipts', label: 'Receipts' },
  { id: 'notifications', label: 'Notifications' },
];
export type Tab = Category | 'all';
export const categoryLabel = (c: string | null | undefined) => CATEGORIES.find((x) => x.id === c)?.label ?? '';

/** The open inbox tab, or null where there are no tabs: other folders, searches, starred mail. */
export function currentTab(prefs: Pick<Prefs, 'inbox_tabs'> | undefined, inbox: boolean, params: URLSearchParams): Tab | null {
  if (!inbox || prefs?.inbox_tabs === false) return null;
  if (params.get('q') || params.get('to') || params.get('s') || params.get('flagged') === '1') return null;
  const t = params.get('tab');
  return t === 'all' ? 'all' : (CATEGORIES.find((c) => c.id === t)?.id ?? 'people');
}

/** A saved page of the whole inbox, cut down to one tab. Mail whose tab is not known stays. */
export const inTab = (list: Summary[], c: string) => list.filter((m) => !m.category || m.category === c);

export interface Newsletter {
  account_id: number;
  address: string;
  name: string | null;
  count: number;
  read: number;
  inbox: number;
  /** mails of the last 90 days */
  recent: number;
  last: number;
  way: 'one_click' | 'mail' | 'page' | null;
  folder: string;
  uid: number;
  unsubscribed_at: number | null;
}

export const letterKey = (n: Pick<Newsletter, 'account_id' | 'address'>) => `${n.account_id}|${n.address}`;

/** Lists get a few days to take an address off. */
export const stillSending = (n: Newsletter) => !!n.unsubscribed_at && n.last > n.unsubscribed_at + 3 * 86400;

export type LetterSort = 'most' | 'unread' | 'newest';
export function sortLetters(list: Newsletter[], by: LetterSort): Newsletter[] {
  const order: Record<LetterSort, (a: Newsletter, b: Newsletter) => number> = {
    most: (a, b) => b.recent - a.recent || b.count - a.count,
    // the ones nobody reads first, and among them the busiest
    unread: (a, b) => a.read / a.count - b.read / b.count || b.count - a.count,
    newest: (a, b) => b.last - a.last,
  };
  return [...list].sort((a, b) => order[by](a, b) || a.address.localeCompare(b.address));
}
