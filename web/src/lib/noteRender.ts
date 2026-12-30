// Markdown with what notes need on top: [[links]], ![[files and notes]], #tags, callouts,
// ==marks==, footnotes, checkboxes and diagrams.

import { Marked, type Tokens } from 'marked';
import DOMPurify from 'dompurify';
import { properties } from './noteText';

export interface RenderContext {
  /** Whether [[target]] leads somewhere. */
  exists: (target: string) => boolean;
  file: (name: string) => { url: string; name: string; mime: string } | undefined;
  /** Text of a note that is shown inside another one. */
  embed?: (target: string) => { title: string; body: string } | undefined;
  /** Checkboxes can be clicked. */
  tasks?: boolean;
}

export interface Rendered {
  html: string;
  tasks: number;
}

const esc = (s: string) => s.replace(/&/g, '&amp;').replace(/</g, '&lt;').replace(/>/g, '&gt;').replace(/"/g, '&quot;');

const CALLOUTS: Record<string, string> = {
  note: 'blue', info: 'blue', todo: 'blue', abstract: 'teal', summary: 'teal', tldr: 'teal', tip: 'teal', hint: 'teal', important: 'purple',
  success: 'green', check: 'green', done: 'green', question: 'orange', help: 'orange', faq: 'orange', warning: 'orange', caution: 'orange', attention: 'orange',
  failure: 'red', fail: 'red', missing: 'red', danger: 'red', error: 'red', bug: 'red', example: 'purple', quote: 'gray', cite: 'gray',
};
/** Tags that people write in Markdown. They lose every attribute. */
const PLAIN_TAGS = /^(br|hr|b|i|u|s|em|strong|del|ins|sub|sup|kbd|mark|small|details|summary|p|div|span|ul|ol|li|table|thead|tbody|tr|td|th|h[1-6]|blockquote|code|pre)$/i;

let ctx: RenderContext;
let count = { tasks: 0, headings: 0, depth: 0 };
let notes: { id: string; text: string }[] = [];

function picture(url: string, alt: string, size?: string) {
  const w = /^(\d+)/.exec(size ?? '')?.[1];
  return `<img src="${esc(url)}" alt="${esc(alt)}" loading="lazy" referrerpolicy="no-referrer"${w ? ` width="${w}"` : ''}>`;
}

const base = (s: string) => s.split('/').pop()!;

function show(target: string, label?: string): string {
  const f = ctx.file(base(target));
  if (f) {
    if (f.mime.startsWith('image/')) return picture(f.url, f.name, label);
    if (f.mime.startsWith('audio/')) return `<audio controls preload="none" src="${esc(f.url)}"></audio>`;
    if (f.mime.startsWith('video/')) return `<video controls preload="metadata" src="${esc(f.url)}"></video>`;
    return `<a class="pn-file" href="${esc(f.url)}" target="_blank" rel="noopener">${esc(label || f.name)}</a>`;
  }
  const n = count.depth < 3 ? ctx.embed?.(target) : undefined;
  if (!n) return wiki(target, label);
  count.depth++;
  const html = parse(n.body);
  count.depth--;
  return `<div class="pn-embed"><a class="pn-embed-title" data-note="${esc(target)}">${esc(n.title)}</a>${html}</div>`;
}

function wiki(target: string, label?: string, heading = ''): string {
  const f = target ? ctx.file(base(target)) : undefined;
  if (f) return `<a class="pn-file" href="${esc(f.url)}" target="_blank" rel="noopener">${esc(label || f.name)}</a>`;
  const text = label || (target ? base(target) + (heading ? ` › ${heading.slice(1)}` : '') : heading.slice(1));
  const missing = target && !ctx.exists(target);
  return `<a class="pn-link${missing ? ' pn-missing' : ''}" data-note="${esc(target)}" data-heading="${esc(heading.slice(1))}">${esc(text)}</a>`;
}

/** An address without a protocol means something in the notes. */
function own(href: string): string | null {
  if (/^[a-z][a-z0-9+.-]*:|^\/\//i.test(href)) return null;
  try {
    return decodeURIComponent(href).replace(/^\.?\//, '');
  } catch {
    return href;
  }
}

const md: Marked = new Marked({
  gfm: true,
  breaks: true,
  extensions: [
    {
      name: 'comment',
      level: 'block',
      start: (s: string) => /^%%/m.exec(s)?.index,
      tokenizer(s: string) {
        const m = /^%%[\s\S]*?%%(?:\n|$)/.exec(s);
        return m ? { type: 'comment', raw: m[0] } : undefined;
      },
      renderer: () => '',
    },
    {
      name: 'formula',
      level: 'block',
      start: (s: string) => /^\$\$/m.exec(s)?.index,
      tokenizer(s: string) {
        const m = /^\$\$([\s\S]+?)\$\$[ \t]*(?:\n|$)/.exec(s);
        return m ? { type: 'formula', raw: m[0], text: m[1]!.trim() } : undefined;
      },
      renderer: (t: Tokens.Generic) => `<div class="pn-math">${esc(t.text)}</div>`,
    },
    {
      name: 'math',
      level: 'inline',
      start: (s: string) => s.indexOf('$'),
      tokenizer(s: string) {
        const m = /^\$\$([^$\n]+)\$\$|^\$((?:\\.|[^$\\\n])+)\$(?!\d)/.exec(s);
        // "$5 and $10" are prices
        if (!m || (m[2] && m[2] !== m[2].trim())) return undefined;
        return { type: 'math', raw: m[0], text: (m[1] ?? m[2])!.trim(), wide: !!m[1] };
      },
      renderer: (t: Tokens.Generic) => `<span class="pn-math${t.wide ? ' pn-wide' : ''}">${esc(t.text)}</span>`,
    },
    {
      name: 'hidden',
      level: 'inline',
      start: (s: string) => s.indexOf('%%'),
      tokenizer(s: string) {
        const m = /^%%[\s\S]*?%%/.exec(s);
        return m ? { type: 'hidden', raw: m[0] } : undefined;
      },
      renderer: () => '',
    },
    {
      name: 'wiki',
      level: 'inline',
      start: (s: string) => /!?\[\[/.exec(s)?.index,
      tokenizer(s: string) {
        const m = /^(!?)\[\[([^[\]|#\n]*)(#[^[\]|\n]*)?(?:\\?\|([^[\]\n]*))?\]\]/.exec(s);
        if (!m || !(m[2] || m[3])) return undefined;
        return { type: 'wiki', raw: m[0], embed: !!m[1], target: m[2]!.trim(), heading: m[3] ?? '', label: m[4]?.trim() };
      },
      renderer: (t: Tokens.Generic) => (t.embed && t.target ? show(t.target, t.label) : wiki(t.target, t.label, t.heading)),
    },
    {
      name: 'tag',
      level: 'inline',
      start: (s: string) => {
        const m = /(^|[\s(])#(?=[\p{L}\p{N}_/-]*[\p{L}_])/u.exec(s);
        return m ? m.index + m[1]!.length : undefined;
      },
      tokenizer(s: string) {
        const m = /^#([\p{L}\p{N}_/-]*[\p{L}_][\p{L}\p{N}_/-]*)/u.exec(s);
        return m ? { type: 'tag', raw: m[0], tag: m[1] } : undefined;
      },
      renderer: (t: Tokens.Generic) => `<a class="pn-tag" data-tag="${esc(t.tag)}">#${esc(t.tag)}</a>`,
    },
    {
      name: 'marked',
      level: 'inline',
      start: (s: string) => s.indexOf('=='),
      tokenizer(s: string) {
        const m = /^==(?=\S)([^\n]*?\S)==/.exec(s);
        return m ? { type: 'marked', raw: m[0], tokens: this.lexer.inlineTokens(m[1]!) } : undefined;
      },
      renderer(t: Tokens.Generic) {
        return `<mark>${this.parser.parseInline(t.tokens!)}</mark>`;
      },
    },
    {
      name: 'footnote',
      level: 'block',
      start: (s: string) => /^\[\^[^\]\n]+\]:/m.exec(s)?.index,
      tokenizer(s: string) {
        const m = /^\[\^([^\]\n]+)\]:[ \t]*([^\n]*(?:\n(?!\n|\[\^)[^\n]+)*)(?:\n+|$)/.exec(s);
        return m ? { type: 'footnote', raw: m[0], id: m[1], text: m[2] } : undefined;
      },
      renderer: (t: Tokens.Generic) => {
        notes.push({ id: t.id, text: t.text });
        return '';
      },
    },
    {
      name: 'footref',
      level: 'inline',
      start: (s: string) => s.indexOf('[^'),
      tokenizer(s: string) {
        const m = /^\[\^([^\]\n]+)\](?!:)/.exec(s);
        return m ? { type: 'footref', raw: m[0], id: m[1] } : undefined;
      },
      renderer: (t: Tokens.Generic) => `<sup><a class="pn-jump" data-jump="${esc(t.id)}">${esc(t.id)}</a></sup>`,
    },
  ],
  renderer: {
    heading({ tokens, depth }) {
      const id = count.depth ? '' : ` data-h="${count.headings++}"`;
      return `<h${depth}${id}>${this.parser.parseInline(tokens)}</h${depth}>`;
    },
    code({ text, lang }) {
      const kind = /^[\w+#-]*/.exec(lang ?? '')![0];
      const code = `<pre><code${kind ? ` data-lang="${esc(kind.toLowerCase())}"` : ''}>${esc(text)}</code></pre>`;
      return kind === 'mermaid' ? `<div class="pn-diagram">${code}</div>` : kind ? `<div class="pn-code"><span>${esc(kind)}</span>${code}</div>` : code;
    },
    blockquote({ tokens, text }) {
      const m = /^\[!([\w-]+)\]([+-]?)[ \t]*([^\n]*)\n?([\s\S]*)$/.exec(text);
      if (!m) return `<blockquote>${this.parser.parse(tokens)}</blockquote>`;
      const kind = m[1]!.toLowerCase();
      const title = m[3] ? (md.parseInline(m[3], { async: false }) as string) : esc(kind[0]!.toUpperCase() + kind.slice(1));
      const body = m[4] ? (md.parse(m[4], { async: false }) as string) : '';
      const cls = `pn-callout pn-${CALLOUTS[kind] ?? 'blue'}`;
      if (m[2]) return `<details class="${cls}"${m[2] === '+' ? ' open' : ''}><summary>${title}</summary>${body}</details>`;
      return `<div class="${cls}"><strong>${title}</strong>${body}</div>`;
    },
    checkbox({ checked }) {
      const mine = ctx.tasks && !count.depth;
      const n = count.depth ? '' : ` data-task="${count.tasks++}"`;
      return `<input type="checkbox"${n}${checked ? ' checked' : ''}${mine ? '' : ' disabled'}> `;
    },
    link({ href, title, tokens }) {
      const text = this.parser.parseInline(tokens);
      const inside = own(href);
      if (inside !== null) {
        const [target, heading = ''] = inside.split('#') as [string, string?];
        const f = target ? ctx.file(base(target)) : undefined;
        if (f) return `<a class="pn-file" href="${esc(f.url)}" target="_blank" rel="noopener">${text}</a>`;
        const missing = target && !ctx.exists(target);
        return `<a class="pn-link${missing ? ' pn-missing' : ''}" data-note="${esc(target)}" data-heading="${esc(heading)}">${text}</a>`;
      }
      if (!/^(https?|mailto|tel):/i.test(href)) return text;
      return `<a href="${esc(href)}"${title ? ` title="${esc(title)}"` : ''} target="_blank" rel="noopener noreferrer">${text}</a>`;
    },
    image({ href, text }) {
      const inside = own(href);
      const [alt, size] = text.split('|') as [string, string?];
      if (inside !== null) return ctx.file(base(inside)) ? show(inside, size) : `<span class="pn-missing">${esc(alt || inside)}</span>`;
      return /^(https?:|data:image\/)/i.test(href) ? picture(href, alt, size) : esc(alt);
    },
    html({ text }) {
      return text.replace(/<!--[\s\S]*?(-->|$)/g, '').replace(/<(\/?)([a-zA-Z][\w-]*)?[^<>]*>?/g, (all, slash: string, name = '') => {
        if (/^img$/i.test(name)) {
          const src = /\ssrc\s*=\s*["']?([^"'\s>]+)/i.exec(all)?.[1] ?? '';
          const width = /\swidth\s*=\s*["']?(\d+)/i.exec(all)?.[1];
          return /^https?:/i.test(src) ? picture(src, '', width) : '';
        }
        return PLAIN_TAGS.test(name) ? `<${slash}${name.toLowerCase()}>` : esc(all);
      });
    },
  },
});

function parse(body: string): string {
  return md.parse(body.slice(properties(body).end), { async: false }) as string;
}

export function renderNote(body: string, context: RenderContext): Rendered {
  ctx = context;
  count = { tasks: 0, headings: 0, depth: 0 };
  notes = [];
  let html = parse(body);
  if (notes.length) {
    const list = notes.splice(0);
    html += `<section class="pn-footnotes">${list.map((n) => `<p data-foot="${esc(n.id)}"><sup>${esc(n.id)}</sup> ${md.parseInline(n.text, { async: false }) as string}</p>`).join('')}</section>`;
  }
  const clean = DOMPurify.sanitize(html, {
    ALLOWED_TAGS: [
      'a', 'audio', 'b', 'blockquote', 'br', 'code', 'del', 'details', 'div', 'em', 'h1', 'h2', 'h3', 'h4', 'h5', 'h6', 'hr', 'i', 'img', 'input', 'ins',
      'kbd', 'li', 'mark', 'ol', 'p', 'pre', 's', 'section', 'small', 'span', 'strong', 'sub', 'summary', 'sup', 'table', 'tbody', 'td', 'th', 'thead', 'tr', 'u', 'ul', 'video',
    ],
    ALLOWED_ATTR: ['align', 'alt', 'checked', 'class', 'controls', 'disabled', 'href', 'loading', 'open', 'preload', 'referrerpolicy', 'rel', 'src', 'start', 'target', 'title', 'type', 'width'],
    ALLOW_DATA_ATTR: true,
    ADD_DATA_URI_TAGS: ['img'],
    RETURN_TRUSTED_TYPE: false,
  });
  return { html: String(clean), tasks: count.tasks };
}
