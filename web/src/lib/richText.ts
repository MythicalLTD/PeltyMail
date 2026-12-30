import type { Editor } from '@tiptap/react';
import StarterKit from '@tiptap/starter-kit';
import Placeholder from '@tiptap/extension-placeholder';
import Image from '@tiptap/extension-image';
import { Table, TableCell, TableHeader, TableRow } from '@tiptap/extension-table';
import { TextStyleKit } from '@tiptap/extension-text-style';
import TextAlign from '@tiptap/extension-text-align';
import { escapeHtml, htmlToText } from './format';

/* ---------- what the editor can hold ---------- */

const Picture = Image.extend({
  // never file:, blob: or cid: addresses, which only work on the computer they came from
  parseHTML: () => [{ tag: 'img[src^="data:image/"]' }, { tag: 'img[src^="http"]' }],
}).configure({ allowBase64: true, resize: { enabled: true, minWidth: 16, minHeight: 16, alwaysPreserveAspectRatio: true } });

const LINE = /(^|;)\s*border[^:;]*:[^;]*\b(solid|double|dashed|dotted|ridge|groove|inset|outset)\b/i;

/** Tables used for layout, such as a logo next to a name, have no lines. */
const hasNoLines = (t: HTMLElement) =>
  t.dataset.plain
    ? t.dataset.plain === 'true'
    : !(Number(t.getAttribute('border')) > 0) && ![t, ...t.querySelectorAll('td, th')].some((c) => LINE.test(c.getAttribute('style') ?? ''));

const MailTable = Table.extend({
  addAttributes() {
    return {
      ...this.parent?.(),
      plain: { default: false, parseHTML: hasNoLines, renderHTML: (a: Record<string, unknown>) => ({ 'data-plain': String(!!a.plain) }) },
    };
  },
});

export const mailExtensions = (placeholder: string) => [
  StarterKit.configure({ link: { openOnClick: false, autolink: true } }),
  Placeholder.configure({ placeholder }),
  Picture,
  MailTable,
  TableRow,
  TableHeader,
  TableCell,
  TextStyleKit.configure({ lineHeight: false }),
  TextAlign.configure({ types: ['heading', 'paragraph'] }),
];

/* ---------- what is sent ---------- */

/** Mail programs do not have our styles, so tables and pictures carry their own. */
export function mailHtml(html: string): string {
  if (!/<(table|img)\b/i.test(html)) return html;
  const doc = new DOMParser().parseFromString(html, 'text/html');
  for (const t of doc.querySelectorAll('table')) {
    const lines = t.dataset.plain !== 'true';
    t.removeAttribute('data-plain');
    t.style.borderCollapse = 'collapse';
    for (const c of t.querySelectorAll<HTMLElement>('td, th')) {
      if (c.closest('table') !== t) continue;
      if (lines) c.style.border = '1px solid #b8bcc4';
      c.style.padding = lines ? '6px 10px' : '0 12px 0 0';
      c.style.verticalAlign = 'top';
      if (c.tagName === 'TH') c.style.textAlign = 'left';
      for (const p of c.querySelectorAll<HTMLElement>(':scope > p')) p.style.margin = '0';
    }
  }
  for (const i of doc.querySelectorAll('img')) {
    i.style.maxWidth = '100%';
    i.style.height = 'auto';
  }
  return doc.body.innerHTML;
}

/** Keep in step with `is_rich` on the server. */
export const isRich = (signature: string) => /^\s*<(p|div|table|img|ul|ol|h[1-6]|blockquote)[\s>]/i.test(signature);

const lines = (text: string) => escapeHtml(text).split('\n').join('<br>');

export const signatureAsHtml = (s: string) => (isRich(s) ? s : s ? `<p>${lines(s)}</p>` : '');

/** The signature as it goes under a message; the class lets "Undo send" take it off again. */
export function signatureBlock(signature: string): { html: string; text: string } {
  const s = signature.trim();
  if (!s) return { html: '', text: '' };
  const inner = isRich(s) ? `<p>--</p>${s}` : `<p>--<br>${lines(s)}</p>`;
  return { html: `<div class="pm-signature">${inner}</div>`, text: `\n\n-- \n${isRich(s) ? htmlToText(s) : s}` };
}

export function withoutSignature(html: string): string {
  if (!html.includes('pm-signature')) return html;
  const doc = new DOMParser().parseFromString(html, 'text/html');
  [...doc.querySelectorAll('.pm-signature')].pop()?.remove();
  return doc.body.innerHTML;
}

/* ---------- pasting ---------- */

const KEEP = /^(font-weight|font-style|text-decoration(-line)?|text-align|border(-(top|right|bottom|left))?)$/;
const KEEP_LOOK = /^(color|font-size|font-family)$/;

/** Black, white and near them: the theme picks these, or the text could not be read in dark mode. */
function plainColour(c: string) {
  const n = c.match(/\d+/g)?.slice(0, 3).map(Number);
  return !n || n.length < 3 || Math.max(...n) < 70 || Math.min(...n) > 225;
}

function wordLists(doc: Document) {
  const level = (el: Element | null) => (el?.tagName === 'P' ? Number(el.getAttribute('style')?.match(/mso-list:[^;]*level(\d+)/i)?.[1] ?? 0) : 0);
  for (const first of [...doc.querySelectorAll('p')]) {
    if (!first.isConnected || !level(first)) continue;
    const open: HTMLElement[] = [];
    const spot = doc.createComment('');
    first.before(spot);
    let el: Element | null = first;
    while (el && level(el)) {
      const next: Element | null = el.nextElementSibling;
      const depth = level(el);
      const mark = [...el.querySelectorAll('span')].find((s) => /mso-list:\s*ignore/i.test(s.getAttribute('style') ?? ''));
      const numbered = /^\s*\(?[0-9a-z]{1,4}[.)]/i.test(mark?.textContent ?? '');
      mark?.remove();
      while (open.length > depth) open.pop();
      if (!open.length || open.length < depth) {
        const list = doc.createElement(numbered ? 'ol' : 'ul');
        const parent = open.at(-1);
        if (parent) (parent.lastElementChild ?? parent).append(list);
        else spot.before(list);
        open.push(list);
      }
      const item = doc.createElement('li');
      const p = doc.createElement('p');
      p.append(...el.childNodes);
      item.append(p);
      open.at(-1)!.append(item);
      el.remove();
      el = next;
    }
    spot.remove();
  }
}

/** Pasted text keeps its meaning (bold, links, lists, tables, pictures), not its fonts and colours. */
export function cleanPaste(html: string, keepLook = false): string {
  if (html.includes('data-pm-slice')) return html; // our own editor
  const doc = new DOMParser().parseFromString(html, 'text/html');
  wordLists(doc);
  doc.querySelectorAll('style, script, meta, link, title, xml').forEach((e) => e.remove());
  const notes = doc.createTreeWalker(doc, NodeFilter.SHOW_COMMENT);
  const gone: Node[] = [];
  while (notes.nextNode()) gone.push(notes.currentNode);
  gone.forEach((n) => n.parentNode?.removeChild(n));
  for (const i of doc.querySelectorAll('img')) {
    const src = i.getAttribute('src') ?? '';
    const tiny = [i.getAttribute('width'), i.getAttribute('height')].some((v) => v !== null && parseInt(v, 10) <= 2);
    if (!/^(data:image\/|https?:)/i.test(src) || tiny) i.remove();
  }
  for (const e of doc.querySelectorAll<HTMLElement>('[style], [class], [color], [face]')) {
    // Google Docs wraps everything in <b style="font-weight:normal">
    if (e.tagName === 'B' && /^(normal|400)$/.test(e.style.fontWeight)) {
      e.replaceWith(...e.childNodes);
      continue;
    }
    for (const name of [...e.style]) {
      const keep = KEEP.test(name) || /^border-(top|right|bottom|left)-(style|width|color)$/.test(name) || (keepLook && KEEP_LOOK.test(name) && !(name === 'color' && plainColour(e.style.color)));
      if (!keep) e.style.removeProperty(name);
    }
    if (!e.getAttribute('style')) e.removeAttribute('style');
    e.removeAttribute('class');
  }
  return doc.body.innerHTML;
}

/* ---------- pictures ---------- */

const readUrl = (blob: Blob) =>
  new Promise<string>((resolve, reject) => {
    const r = new FileReader();
    r.onload = () => resolve(String(r.result));
    r.onerror = () => reject(r.error);
    r.readAsDataURL(blob);
  });

const load = (src: string) =>
  new Promise<HTMLImageElement>((resolve, reject) => {
    const i = new window.Image();
    i.onload = () => resolve(i);
    i.onerror = () => reject(new Error('This picture cannot be read'));
    i.src = src;
  });

/** Photos from a phone are huge: made smaller, and turned into a format every mail program shows. */
async function prepare(file: File, max: number, show: number) {
  const src = await readUrl(file);
  const img = await load(src);
  const w = img.naturalWidth || 300;
  const h = img.naturalHeight || 150;
  const size = { width: Math.round(Math.min(w, show)), height: Math.round((h * Math.min(w, show)) / w) };
  const alt = file.name.replace(/\.\w+$/, '');
  const asIs = file.type === 'image/gif' || (/^image\/(png|jpeg)$/.test(file.type) && w <= max && file.size < 1_000_000);
  if (asIs) return { src, alt, ...size };
  const canvas = document.createElement('canvas');
  canvas.width = Math.min(w, max);
  canvas.height = Math.max(1, Math.round((h * canvas.width) / w));
  const g = canvas.getContext('2d')!;
  g.drawImage(img, 0, 0, canvas.width, canvas.height);
  if (file.type !== 'image/jpeg') {
    const png = canvas.toDataURL('image/png');
    if (png.length < 1_000_000) return { src: png, alt, ...size };
  }
  g.globalCompositeOperation = 'destination-over';
  g.fillStyle = '#fff';
  g.fillRect(0, 0, canvas.width, canvas.height);
  return { src: canvas.toDataURL('image/jpeg', 0.85), alt, ...size };
}

/** Puts pictures into the text. Returns the files that this browser cannot show. */
export async function insertPictures(editor: Editor, files: File[], opts: { pos?: number; small?: boolean; room?: number } = {}): Promise<{ failed: File[]; full: boolean }> {
  const failed: File[] = [];
  const nodes: { type: string; attrs: Record<string, unknown> }[] = [];
  let room = opts.room ?? Infinity;
  let full = false;
  for (const f of files) {
    try {
      const attrs = await prepare(f, opts.small ? 480 : 1600, opts.small ? 200 : 600);
      room -= attrs.src.length * 0.75;
      if (room < 0) full = true;
      else nodes.push({ type: 'image', attrs });
    } catch {
      failed.push(f);
    }
  }
  if (nodes.length && !editor.isDestroyed) {
    const at = opts.pos === undefined ? undefined : Math.min(opts.pos, editor.state.doc.content.size);
    // a line after them to go on writing: a selected picture would be replaced by the next letter
    const all = [...nodes, { type: 'paragraph' }];
    if (at === undefined) editor.chain().focus().insertContent(all).run();
    else editor.chain().insertContentAt(at, all).focus().run();
  }
  return { failed, full };
}

/** Files that were pasted, unless the text next to them is what was meant (Word and Excel add a picture of it). */
export function pastedFiles(data: DataTransfer | null): File[] {
  const files = [...(data?.files ?? [])];
  if (!files.length) return [];
  const html = data!.getData('text/html');
  const text = html && new DOMParser().parseFromString(html, 'text/html').body.textContent?.trim();
  return text ? [] : files;
}

/* ---------- "you forgot the attachment" ---------- */

const WORDS =
  /(^|[^\p{L}])(attached|attachments?|enclosed|ata[sșş]ez|ata[sșş]at(ul|a|ă|e|ele)?|ata[sșş]ament(ul|e|ele)?|anex(ez|at|ată|ate|ele)|angehängt|anhang|anbei|ci-jointe?s?|pi[eè]ces? jointes?|adjunt[oa]s?|allegat[oi])(?!\p{L})/iu;

/** Whether the person's own words, not the quoted ones, speak of an attachment. */
export function speaksOfAttachment(html: string, subject = ''): boolean {
  const doc = new DOMParser().parseFromString(html, 'text/html');
  doc.querySelectorAll('blockquote, .pm-signature').forEach((e) => e.remove());
  const own = (doc.body.innerHTML.split('---------- Forwarded message')[0] ?? '').normalize('NFC');
  return !/<img\b/i.test(own) && WORDS.test(`${subject}\n${htmlToText(own)}`);
}
