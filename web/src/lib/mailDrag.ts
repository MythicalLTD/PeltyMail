import type { Folder } from './api';

/** Messages being dragged from the list. The sidebar only decides where they land. */
export interface MailDrag {
  accountId: number;
  /** Where they are now; dropping them back there does nothing. */
  folder: string;
  drop: (target: Folder) => void;
}

const TYPE = 'application/x-peltymail-messages';
let current: MailDrag | null = null;

export function startMailDrag(e: React.DragEvent, count: number, drag: MailDrag) {
  current = drag;
  e.dataTransfer.effectAllowed = 'move';
  e.dataTransfer.setData(TYPE, String(count));
  const pill = document.createElement('div');
  pill.className = 'pm-drag-pill';
  pill.textContent = `${count} message${count === 1 ? '' : 's'}`;
  document.body.append(pill);
  e.dataTransfer.setDragImage(pill, -12, -8);
  // the browser takes its picture of the pill right after this event
  setTimeout(() => pill.remove(), 0);
}

export const endMailDrag = () => (current = null);
export const mailDrag = () => current;

/** Mail can't be moved between accounts, nor into the folder it is already in. */
export const canDrop = (accountId: number, f: Folder) =>
  !!current && current.accountId === accountId && current.folder !== f.path && f.selectable;
