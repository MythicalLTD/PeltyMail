import { useEffect, useMemo, useRef, useState } from 'react';

/**
 * Renders already-sanitized email HTML inside a sandboxed iframe.
 * - no scripts can run (no `allow-scripts`)
 * - remote content (images, CSS url(), fonts) is blocked by CSP until the user allows it
 * - links open in a new tab
 */
export function MailFrame({ html, allowRemote }: { html: string; allowRemote: boolean }) {
  const ref = useRef<HTMLIFrameElement>(null);
  const [height, setHeight] = useState(200);

  const doc = useMemo(() => {
    const img = allowRemote ? "img-src data: https: http:; media-src https:; font-src data: https:;" : 'img-src data:; font-src data:;';
    const csp = `default-src 'none'; style-src 'unsafe-inline' ${allowRemote ? 'https:' : ''}; ${img}`;
    return `<!doctype html><html><head><meta charset="utf-8">
<meta http-equiv="Content-Security-Policy" content="${csp}">
<meta name="viewport" content="width=device-width, initial-scale=1">
<base target="_blank">
<style>
  html,body{margin:0;padding:0;background:#fff;color:#111;}
  body{padding:18px;font:15px/1.55 -apple-system,BlinkMacSystemFont,'Segoe UI',Roboto,Inter,sans-serif;word-wrap:break-word;overflow-wrap:anywhere;}
  img{max-width:100%;height:auto;}
  table{max-width:100% !important;}
  pre{white-space:pre-wrap;}
  blockquote{margin:0 0 0 4px;padding-left:12px;border-left:3px solid #cbd5e1;color:#475569;}
  a{color:#0b0b0f;text-decoration:underline;}
</style></head><body>${html}</body></html>`;
  }, [html, allowRemote]);

  useEffect(() => {
    const frame = ref.current;
    if (!frame) return;
    let ro: ResizeObserver | undefined;
    const measure = () => {
      const d = frame.contentDocument;
      if (!d?.body) return;
      setHeight(Math.max(d.documentElement.scrollHeight, d.body.scrollHeight) + 2);
    };
    const onLoad = () => {
      measure();
      const d = frame.contentDocument;
      if (d?.body && 'ResizeObserver' in window) {
        ro = new ResizeObserver(measure);
        ro.observe(d.body);
      }
      d?.querySelectorAll('img').forEach((img) => img.addEventListener('load', measure));
    };
    frame.addEventListener('load', onLoad);
    return () => {
      frame.removeEventListener('load', onLoad);
      ro?.disconnect();
    };
  }, [doc]);

  return (
    <iframe
      ref={ref}
      title="Message"
      className="pm-mail-frame"
      // allow-same-origin (without allow-scripts) only lets *us* measure the height
      sandbox="allow-same-origin allow-popups allow-popups-to-escape-sandbox"
      srcDoc={doc}
      style={{ height }}
    />
  );
}
