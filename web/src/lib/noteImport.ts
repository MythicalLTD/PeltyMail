// Bringing in Markdown files, whole folders and zip files, such as an Obsidian vault.

import { addFile, addNotes } from './notes';

interface Entry {
  path: string;
  at: number;
  read: () => Promise<Blob>;
}

const MAX_UNPACKED = 25 * 1024 * 1024;

async function inflate(data: Blob, size: number): Promise<Blob> {
  const reader = data.stream().pipeThrough(new DecompressionStream('deflate-raw')).getReader();
  const parts: BlobPart[] = [];
  let n = 0;
  for (;;) {
    const { done, value } = await reader.read();
    if (done) return new Blob(parts);
    n += value.length;
    if (n > size) throw new Error('The zip file is damaged');
    parts.push(value as BlobPart);
  }
}

/** The list of files is at the end of a zip file. */
async function unzip(zip: Blob): Promise<Entry[]> {
  const tail = new DataView(await zip.slice(Math.max(0, zip.size - 65_558)).arrayBuffer());
  let end = tail.byteLength - 22;
  while (end >= 0 && tail.getUint32(end, true) !== 0x06054b50) end--;
  if (end < 0) throw new Error('This is not a zip file');
  const start = tail.getUint32(end + 16, true);
  const list = new DataView(await zip.slice(start, start + tail.getUint32(end + 12, true)).arrayBuffer());
  const out: Entry[] = [];
  for (let p = 0; p + 46 <= list.byteLength && list.getUint32(p, true) === 0x02014b50; ) {
    const [method, time, date] = [list.getUint16(p + 10, true), list.getUint16(p + 12, true), list.getUint16(p + 14, true)];
    const [packed, size, nameLen] = [list.getUint32(p + 20, true), list.getUint32(p + 24, true), list.getUint16(p + 28, true)];
    const offset = list.getUint32(p + 42, true);
    const path = new TextDecoder().decode(new Uint8Array(list.buffer, p + 46, nameLen));
    const at = new Date(1980 + (date >> 9), ((date >> 5) & 15) - 1, date & 31, time >> 11, (time >> 5) & 63).getTime() / 1000;
    p += 46 + nameLen + list.getUint16(p + 30, true) + list.getUint16(p + 32, true);
    if (path.endsWith('/')) continue;
    out.push({
      path,
      at,
      read: async () => {
        if (size > MAX_UNPACKED) throw new Error(`“${path}” is larger than 25 MB`);
        const head = new DataView(await zip.slice(offset, offset + 30).arrayBuffer());
        const from = offset + 30 + head.getUint16(26, true) + head.getUint16(28, true);
        const data = zip.slice(from, from + packed);
        return method === 0 ? data : inflate(data, size);
      },
    });
  }
  return out;
}

const TYPES: Record<string, string> = {
  png: 'image/png', jpg: 'image/jpeg', jpeg: 'image/jpeg', gif: 'image/gif', webp: 'image/webp', avif: 'image/avif', svg: 'image/svg+xml',
  pdf: 'application/pdf', mp3: 'audio/mpeg', m4a: 'audio/mp4', ogg: 'audio/ogg', wav: 'audio/wav', mp4: 'video/mp4', webm: 'video/webm',
};

export interface Imported {
  notes: number;
  files: number;
  problems: string[];
}

export async function importNotes(picked: File[], progress: (text: string) => void): Promise<Imported> {
  let all: Entry[] = [];
  for (const f of picked) {
    if (/\.zip$/i.test(f.name)) all.push(...(await unzip(f)));
    else all.push({ path: f.webkitRelativePath || f.name, at: f.lastModified / 1000, read: async () => f });
  }
  // settings of Obsidian and of the computer are not notes
  all = all.filter((e) => !e.path.split('/').some((s) => s.startsWith('.') || s === '__MACOSX'));
  // the folder that holds everything is the vault itself
  const top = all[0]?.path.split('/')[0];
  if (all.length > 1 && all.every((e) => e.path.startsWith(`${top}/`))) for (const e of all) e.path = e.path.slice(top!.length + 1);

  const problems: string[] = [];
  const renamed = new Map<string, string>();
  const isNote = (e: Entry) => /\.(md|markdown|txt)$/i.test(e.path);
  const files = all.filter((e) => !isNote(e));
  let done = 0;
  for (const e of files) {
    progress(`Files: ${++done} of ${files.length}`);
    const name = e.path.split('/').pop()!;
    try {
      const type = TYPES[name.split('.').pop()!.toLowerCase()] ?? 'application/octet-stream';
      const saved = await addFile(new File([await e.read()], name, { type }));
      if (saved !== name) renamed.set(name, saved);
    } catch (err) {
      problems.push(`${name}: ${(err as Error).message}`);
    }
  }
  progress('Notes');
  const notes = [];
  for (const e of all.filter(isNote)) {
    const parts = e.path.split('/');
    const title = parts.pop()!.replace(/\.\w+$/, '');
    try {
      let body = (await (await e.read()).text()).replace(/^\uFEFF/, '').replace(/\r\n/g, '\n');
      for (const [from, to] of renamed) body = body.replaceAll(`[[${from}`, `[[${to}`).replaceAll(encodeURI(from), encodeURI(to));
      notes.push({ title, folder: parts.join('/'), body, at: Math.floor(e.at) || undefined });
    } catch (err) {
      problems.push(`${title}: ${(err as Error).message}`);
    }
  }
  return { notes: addNotes(notes), files: files.length - problems.length, problems };
}
