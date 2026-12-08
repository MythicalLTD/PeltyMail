import { marked } from 'marked';
import DOMPurify from 'dompurify';

marked.setOptions({
  gfm: true,
  breaks: true,
});

/** Convert markdown → sanitized HTML safe for `dangerouslySetInnerHTML`. */
export function renderMarkdown(src: string): string {
  const raw = marked.parse(src || '', { async: false }) as string;
  const clean = String(
    DOMPurify.sanitize(raw, {
      USE_PROFILES: { html: true },
      ALLOWED_TAGS: [
        'a', 'b', 'blockquote', 'br', 'code', 'del', 'em', 'h1', 'h2', 'h3', 'h4', 'hr',
        'i', 'li', 'ol', 'p', 'pre', 'strong', 'table', 'tbody', 'td', 'th', 'thead', 'tr', 'ul',
      ],
      ALLOWED_ATTR: ['href', 'title', 'target', 'rel'],
      ALLOW_DATA_ATTR: false,
      RETURN_TRUSTED_TYPE: false,
    }),
  );
  // force external links to open safely
  return clean.replace(/<a /g, '<a target="_blank" rel="noopener noreferrer" ');
}

/** Loose heuristic: looks like authored markdown, not a random email signature. */
export function looksLikeMarkdown(src: string): boolean {
  const s = (src || '').trim();
  if (s.length < 8) return false;
  return /(^|\n)\s{0,3}(#{1,6}\s|[-*+]\s|\d+\.\s|>\s|```|\[.+\]\(.+\))/m.test(s)
    || /(\*\*[^*]+\*\*|__[^_]+__|`[^`]+`)/.test(s);
}
