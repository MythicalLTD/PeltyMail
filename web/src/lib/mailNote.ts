import { notifications } from '@mantine/notifications';
import type { Detail } from './api';
import { htmlToText } from './format';
import { addNote, startNotes } from './notes';

/** Keeps a mail as a note, to write more next to it. */
export async function saveAsNote(m: Detail, open: (key: string) => void) {
  await startNotes();
  const from = m.from;
  const text = (m.text || (m.html ? htmlToText(m.html) : '')).trim();
  // what looks like Markdown in a mail was not meant so
  const quoted = text.split('\n').map((l) => `> ${l.replace(/([\\`*_[\]#<>|=%$~])/g, '\\$1')}`).join('\n');
  const who = from ? (from.name ? `${from.name} (${from.address})` : from.address) : '';
  const when = m.date ? new Date(m.date).toLocaleString() : '';
  const note = addNote({ title: m.subject || 'Mail', folder: 'Mail', body: `**From:** ${who.replace(/([*_[\]#])/g, '\\$1')}\n**Date:** ${when}\n\n\n\n${quoted}\n` });
  const id = `note-${note.key}`;
  notifications.show({ id, message: 'Saved in Notes. Click to open it.', style: { cursor: 'pointer' }, onClick: () => { notifications.hide(id); open(note.key); } });
}
