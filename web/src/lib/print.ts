import type { Detail } from './api';
import { api } from './api';
import { isDesktopApp } from './desktop';
import { addrFull, fullDate, humanSize } from './format';

const esc = (s: string) => s.replace(/[&<>"]/g, (c) => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;' })[c]!);

/** The printed page: headers, then the message, always dark on white. */
export function printDocument(m: Detail, opts: { allowRemote: boolean; text?: string | null }): string {
  const { allowRemote, text } = opts;
  // same rules as MailFrame: remote content only loads when the reader allowed it
  const csp = `default-src 'none'; style-src 'unsafe-inline' ${allowRemote ? 'https:' : ''}; ${
    allowRemote ? 'img-src data: https: http:; font-src data: https:;' : 'img-src data:; font-src data:;'
  }`;
  const row = (label: string, value: string) => (value ? `<tr><th>${label}</th><td>${esc(value)}</td></tr>` : '');
  const files = m.attachments.filter((a) => !a.inline);
  const body = text ? `<div class="pm-text">${esc(text)}</div>` : m.html || `<div class="pm-text">${esc(m.text || '')}</div>`;
  return `<!doctype html><html><head><meta charset="utf-8">
<meta http-equiv="Content-Security-Policy" content="${csp}">
<title>${esc(m.subject || '(no subject)')}</title>
<style>
  html{background:#fff;color-scheme:light;}
  body{margin:0;color:#000;font:11pt/1.45 -apple-system,BlinkMacSystemFont,'Segoe UI',Helvetica,Arial,sans-serif;overflow-wrap:break-word;}
  .pm-print-head{border-bottom:1px solid #999;margin:0 0 14pt;padding:0 0 8pt;}
  .pm-print-head h1{font-size:15pt;line-height:1.25;margin:0 0 6pt;}
  .pm-print-head th{text-align:left;vertical-align:top;font-weight:600;color:#555;padding:0 10pt 1pt 0;white-space:nowrap;}
  .pm-print-head td{padding:0 0 1pt;}
  .pm-print-head table{font-size:9.5pt;border-collapse:collapse;}
  .pm-text{white-space:pre-wrap;}
  img{max-width:100%;}
  img:not([height]){height:auto;}
  pre{white-space:pre-wrap;}
  blockquote{margin:8pt 0 0;padding:0 0 0 10pt;border-left:2px solid #bbb;}
  ${allowRemote ? '' : 'img[src^="http:"],img[src^="https:"],img[src^="//"]{visibility:hidden;}'}
</style></head><body><div class="pm-print-head"><h1>${esc(m.subject || '(no subject)')}</h1><table>${[
    row('From', m.from ? addrFull(m.from) : ''),
    row('To', m.to.map(addrFull).join(', ')),
    row('Cc', m.cc.map(addrFull).join(', ')),
    row('Date', fullDate(m.date)),
    row('Attachments', files.map((a) => `${a.filename} (${humanSize(a.size)})`).join(', ')),
  ].join('')}</table></div>${body}</body></html>`;
}

/** Opens the print dialog for one message. */
export function printMessage(m: Detail, opts: { allowRemote: boolean; text?: string | null }) {
  if (isDesktopApp) {
    // web views cannot print a frame: the app prints the page itself
    void api.post('/desktop/print', { html: printDocument(m, opts) });
    return;
  }
  document.getElementById('pm-print')?.remove();
  const frame = document.createElement('iframe');
  frame.id = 'pm-print';
  // still no scripts; allow-modals is what lets the print dialog open
  frame.setAttribute('sandbox', 'allow-same-origin allow-modals');
  frame.setAttribute('aria-hidden', 'true');
  frame.tabIndex = -1;
  // kept a page wide, so the mail is laid out like on paper
  frame.style.cssText = 'position:fixed;left:-10000px;top:0;width:800px;height:1000px;border:0;';
  frame.srcdoc = printDocument(m, opts);
  // the load event waits for the images
  frame.onload = () => {
    const w = frame.contentWindow;
    if (!w) return;
    w.addEventListener('afterprint', () => setTimeout(() => frame.remove(), 500));
    w.focus();
    w.print();
  };
  document.body.append(frame);
}
