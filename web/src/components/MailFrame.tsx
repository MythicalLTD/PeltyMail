import { useEffect, useMemo, useRef, useState } from 'react';
import { useComputedColorScheme } from '@mantine/core';

/**
 * True for "plain" HTML (replies, personal mail) that can be rendered inline in the
 * app's own colours on the page background. Designed mail (tables, backgrounds, SVG) keeps
 * its own white page so it never ends up unreadable.
 */
export function isSimpleHtml(html: string): boolean {
  return !/<table|bgcolor|background-image|<svg/i.test(html);
}

/**
 * Renders already-sanitized email HTML inside a sandboxed iframe.
 * - no scripts can run (no `allow-scripts`)
 * - remote content (images, CSS url(), fonts) is blocked by CSP until the user allows it
 * - links open in a new tab
 */
export function MailFrame({ html, allowRemote }: { html: string; allowRemote: boolean }) {
  const ref = useRef<HTMLIFrameElement>(null);
  const [height, setHeight] = useState(80);
  const dark = useComputedColorScheme('dark') === 'dark';
  const adapt = isSimpleHtml(html);

  const doc = useMemo(() => {
    const img = allowRemote ? "img-src data: https: http:; media-src https:; font-src data: https:;" : 'img-src data:; font-src data:;';
    const csp = `default-src 'none'; style-src 'unsafe-inline' ${allowRemote ? 'https:' : ''}; ${img}`;
    const c = dark
      ? { fg: '#f5f5f7', muted: '#98989f', rule: '#48484a', link: '#0a84ff' }
      : { fg: '#1d1d1f', muted: '#6e6e73', rule: '#d2d2d7', link: '#007aff' };
    // Plain mail: app typography and colours, inline on the page.
    // Designed mail: neutral defaults like Apple Mail/Gmail so the sender's layout holds.
    const theme = adapt
      ? `html,body{margin:0;padding:0;background:transparent;color:${c.fg};color-scheme:${dark ? 'dark' : 'light'};}
  body{padding:2px 0 8px;font:15px/1.55 -apple-system,BlinkMacSystemFont,'SF Pro Text','Segoe UI',Inter,Roboto,sans-serif;overflow-wrap:anywhere;}
  ${dark ? `body *{color:inherit !important;background-color:transparent !important;border-color:${c.rule} !important;}` : ''}
  p{margin:0 0 10px;}
  blockquote{margin:10px 0 0;padding:2px 0 2px 12px;border-left:2px solid ${c.rule};color:${c.muted} !important;}
  blockquote *{color:${c.muted} !important;}
  a,a *{color:${c.link} !important;}
  img{max-width:100%;height:auto;border-radius:6px;}`
      : `html{background:#ffffff;color-scheme:light;}
  body{margin:0;padding:16px;color:#1d1d1f;font:14px/normal -apple-system,BlinkMacSystemFont,'Segoe UI',Helvetica,Arial,sans-serif;overflow-wrap:break-word;}
  img{max-width:100%;}
  img:not([height]){height:auto;}
  table{border-collapse:separate;}
  blockquote{margin:8px 0 0;padding:0 0 0 12px;border-left:2px solid #d2d2d7;color:#6e6e73;}
  a{color:#0071e3;}`;
    // blocked remote images: keep their space, hide the broken-image icon and alt text
    const blocked = allowRemote ? '' : `img[src^="http:"],img[src^="https:"],img[src^="//"]{visibility:hidden;}`;
    return `<!doctype html><html><head><meta charset="utf-8">
<meta http-equiv="Content-Security-Policy" content="${csp}">
<meta name="viewport" content="width=device-width, initial-scale=1">
<meta name="color-scheme" content="${adapt && dark ? 'dark' : 'light'}">
<base target="_blank">
<style>
  html{overflow-y:hidden;} /* the reader scrolls, never the frame */
  body{word-wrap:break-word;-webkit-font-smoothing:antialiased;-webkit-text-size-adjust:100%;}
  pre{white-space:pre-wrap;}
  a{text-decoration:none;}
  a:hover{text-decoration:underline;}
  ${theme}
  ${blocked}
</style></head><body>${html}</body></html>`;
  }, [html, allowRemote, dark, adapt]);

  useEffect(() => {
    const frame = ref.current;
    if (!frame) return;
    let ro: ResizeObserver | undefined;
    const measure = () => {
      const d = frame.contentDocument;
      if (!d?.body) return;
      setHeight(Math.ceil(d.documentElement.getBoundingClientRect().height) + 2);
    };
    // Shrink fixed-width (600–700px) newsletters to fit the pane instead of scrolling sideways.
    const fit = () => {
      const d = frame.contentDocument;
      if (!d?.body || adapt) return;
      d.body.style.zoom = '';
      const avail = d.documentElement.clientWidth;
      const need = d.body.scrollWidth;
      if (need > avail + 1) d.body.style.zoom = String(Math.max(0.5, avail / need));
    };
    const onLoad = () => {
      const d = frame.contentDocument;
      // let the email's own page colour (from its <body>) fill the whole sheet
      const root = d?.body?.firstElementChild as HTMLElement | null;
      if (d && root && !adapt && d.body.children.length === 1) {
        const bg = d.defaultView?.getComputedStyle(root).backgroundColor;
        if (bg && bg !== 'rgba(0, 0, 0, 0)' && bg !== 'transparent') d.documentElement.style.background = bg;
      }
      fit();
      measure();
      if (d?.body && 'ResizeObserver' in window) {
        ro = new ResizeObserver(measure);
        ro.observe(d.body);
      }
      d?.querySelectorAll('img').forEach((img) =>
        img.addEventListener('load', () => {
          fit();
          measure();
        }),
      );
    };
    // the pane width changes when the window or sidebar is resized
    const outer = new ResizeObserver(() => {
      fit();
      measure();
    });
    outer.observe(frame);
    frame.addEventListener('load', onLoad);
    return () => {
      frame.removeEventListener('load', onLoad);
      ro?.disconnect();
      outer.disconnect();
    };
  }, [doc, adapt]);

  return (
    <iframe
      ref={ref}
      title="Message"
      className="pm-mail-frame"
      data-adapted={adapt || undefined}
      // allow-same-origin (without allow-scripts) only lets *us* measure the height
      sandbox="allow-same-origin allow-popups allow-popups-to-escape-sandbox"
      srcDoc={doc}
      style={{ height, colorScheme: adapt && dark ? 'dark' : 'light' }}
    />
  );
}
