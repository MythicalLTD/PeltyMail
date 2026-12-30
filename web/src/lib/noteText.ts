// Reading Markdown without drawing it: links, tags, headings, search, merging.

export interface NoteParts {
  links: { target: string; embed: boolean }[];
  tags: string[];
  headings: { level: number; text: string; line: number }[];
  words: number;
  tasks: Task[];
}

export interface Task {
  line: number;
  text: string;
  done: boolean;
  /** `📅 2027-01-31` or `due:2027-01-31` in the text */
  due?: string;
}

const cache = new WeakMap<object, NoteParts>();

export const DUE = /(?:📅|\bdue:)\s*(\d{4}-\d{2}-\d{2})/u;

/** Calls `fn` for every line that is not inside a code block. */
export function eachLine(body: string, fn: (line: string, i: number) => void) {
  let fence = '';
  body.split('\n').forEach((line, i) => {
    const mark = /^\s*(`{3,}|~{3,})/.exec(line)?.[1];
    if (fence) {
      if (mark?.startsWith(fence) && line.trim() === mark) fence = '';
    } else if (mark) fence = mark;
    else fn(line, i);
  });
}

/** The properties at the top (`--- … ---`), and where the text after them begins. */
export function properties(body: string): { text: string; end: number } {
  const m = /^---\r?\n([\s\S]*?\n)?---[ \t]*(\r?\n|$)/.exec(body);
  return m ? { text: m[1] ?? '', end: m[0].length } : { text: '', end: 0 };
}

export function parseNote(note: { body: string }): NoteParts {
  const hit = cache.get(note);
  const { body } = note;
  if (hit) return hit;
  const links: NoteParts['links'] = [];
  const headings: NoteParts['headings'] = [];
  const tags = new Set<string>();
  const tasks: Task[] = [];
  const top = properties(body);
  const listed = /^tags?:[ \t]*(.*(?:\n[ \t]*-[ \t].*)*)/im.exec(top.text)?.[1];
  for (const t of listed?.split(/[\n,[\]]+|\s-\s/) ?? []) {
    const clean = t.replace(/^[\s-]+|["'#\s]+/g, '');
    if (clean) tags.add(clean.toLowerCase());
  }
  const skip = body.slice(0, top.end).split('\n').length - 1;
  eachLine(body.slice(top.end), (raw, i) => {
    const task = /^[\s>]*(?:[-*+]|\d+[.)])\s+\[([ xX])\]\s+(\S.*)$/.exec(raw);
    if (task) tasks.push({ line: i + skip, text: task[2]!, done: task[1] !== ' ', due: DUE.exec(task[2]!)?.[1] });
    const line = raw.replace(/(`+)[^`]*\1/g, ' ');
    const h = /^(#{1,6})\s+(.+?)\s*#*$/.exec(line);
    if (h) headings.push({ level: h[1]!.length, text: h[2]!.replace(/[*_=`]|\[\[([^\]|]*\|)?|\]\]/g, ''), line: i + skip });
    for (const m of line.matchAll(/(!?)\[\[([^[\]|#\n]+)/g)) links.push({ target: m[2]!.trim(), embed: !!m[1] });
    for (const m of line.matchAll(/(^|[\s(])#([\p{L}\p{N}_/-]*[\p{L}_][\p{L}\p{N}_/-]*)/gu)) tags.add(m[2]!.toLowerCase());
  });
  const parts = { tasks, links, headings, tags: [...tags], words: body.slice(top.end).match(/[\p{L}\p{N}]+/gu)?.length ?? 0 };
  cache.set(note, parts);
  return parts;
}

/** Changes the checkbox in a line, if it still is the same one. */
export function toggleLine(body: string, task: Task): string {
  const lines = body.split('\n');
  const line = lines[task.line];
  if (!line?.endsWith(task.text)) return body;
  lines[task.line] = line.replace(/\[[ xX]\]/, task.done ? '[ ]' : '[x]');
  return lines.join('\n');
}

/** Where a note names another one without linking it. */
export function findMention(note: { body: string }, title: string): { at: number; text: string } | null {
  if (title.length < 3 || !note.body.toLowerCase().includes(title.toLowerCase())) return null;
  const re = new RegExp(`(^|[^\\p{L}\\p{N}_])(${title.replace(/[.*+?^${}()|[\]\\]/g, '\\$&')})(?![\\p{L}\\p{N}_])`, 'iu');
  const starts = [0];
  for (let i = note.body.indexOf('\n'); i >= 0; i = note.body.indexOf('\n', i + 1)) starts.push(i + 1);
  const top = properties(note.body).end;
  let found: { at: number; text: string } | null = null;
  eachLine(note.body, (line, i) => {
    if (found || starts[i]! < top) return;
    // links, addresses and code stay as they are
    const m = re.exec(line.replace(/\[\[[^\]]*\]\]|\[[^\]]*\]\([^)]*\)|https?:\/\/\S+|`[^`]*`|\$[^$]*\$/g, (x) => '\0'.repeat(x.length)));
    if (m) found = { at: starts[i]! + m.index + m[1]!.length, text: line.slice(m.index + m[1]!.length, m.index + m[0].length) };
  });
  return found;
}

/** The parts of a presentation, which `---` divides. */
export function slides(body: string): string[] {
  const lines = body.slice(properties(body).end).split('\n');
  const out: string[] = [];
  let from = 0;
  eachLine(lines.join('\n'), (line, i) => {
    if (!/^---+\s*$/.test(line)) return;
    out.push(lines.slice(from, i).join('\n'));
    from = i + 1;
  });
  out.push(lines.slice(from).join('\n'));
  const full = out.filter((s) => s.trim());
  return full.length ? full : [''];
}

/** Changes the nth checkbox of a note. */
export function toggleTask(body: string, nth: number): string {
  const lines = body.split('\n');
  let n = 0;
  const skip = body.slice(0, properties(body).end).split('\n').length - 1;
  eachLine(lines.slice(skip).join('\n'), (line, i) => {
    if (/^[\s>]*(?:[-*+]|\d+[.)])\s+\[[ xX]\]\s+\S/.test(line) && n++ === nth) lines[i + skip] = line.replace(/\[([ xX])\]/, (_, c) => (c === ' ' ? '[x]' : '[ ]'));
  });
  return lines.join('\n');
}

/**
 * Puts two changes of the same text together, line by line. `null` if both changed the same place.
 */
export function merge(base: string, mine: string, theirs: string): string | null {
  if (mine === theirs || theirs === base) return mine;
  if (mine === base) return theirs;
  const b = base.split('\n');
  const span = (x: string[]) => {
    let from = 0;
    while (from < b.length && from < x.length && b[from] === x[from]) from++;
    let end = 0;
    while (end < b.length - from && end < x.length - from && b[b.length - 1 - end] === x[x.length - 1 - end]) end++;
    return { from, to: b.length - end, lines: x.slice(from, x.length - end) };
  };
  const [a, c] = [span(mine.split('\n')), span(theirs.split('\n'))].sort((x, y) => x.from - y.from || x.to - y.to) as [ReturnType<typeof span>, ReturnType<typeof span>];
  if (a.to > c.from || (a.from === c.from && a.to === c.to)) return null;
  return [...b.slice(0, a.from), ...a.lines, ...b.slice(a.to, c.from), ...c.lines, ...b.slice(c.to)].join('\n');
}

const plain = (s: string) => s.normalize('NFD').replace(/\p{M}/gu, '').toLowerCase();

export interface Hit {
  score: number;
  snippet: string;
}

/** Words, "exact words" and #tags, all of which must be there. Letters match without accents. */
export function search(q: string) {
  const terms = [...q.matchAll(/"([^"]+)"|(\S+)/g)].map((m) => plain(m[1] ?? m[2] ?? ''));
  const tags = terms.filter((t) => /^#./.test(t)).map((t) => t.slice(1));
  const words = terms.filter((t) => t && !t.startsWith('#'));
  return (n: { title: string; folder: string; body: string }): Hit | null => {
    if (tags.length) {
      const has = parseNote(n).tags.map(plain);
      if (!tags.every((t) => has.some((h) => h === t || h.startsWith(`${t}/`)))) return null;
    }
    const title = plain(n.title);
    const text = words.length ? plain(n.body) : '';
    let score = 0;
    let at = -1;
    for (const w of words) {
      const inTitle = title.indexOf(w);
      const inText = text.indexOf(w);
      if (inTitle < 0 && inText < 0 && !plain(n.folder).includes(w)) return null;
      score += inTitle === 0 ? 20 : inTitle > 0 ? 10 : 1;
      if (at < 0) at = inText;
    }
    // removing accents can shift places by a few letters, which is fine for a snippet
    const from = Math.max(0, at - 30);
    return { score, snippet: at < 0 ? '' : (from ? '…' : '') + n.body.slice(from, from + 120).replace(/\s+/g, ' ') };
  };
}
