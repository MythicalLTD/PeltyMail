import { memo, useEffect, useMemo, useRef } from 'react';
import { renderNote, type RenderContext } from '../../lib/noteRender';

let diagrams = 0;

async function drawDiagrams(root: HTMLElement, dark: boolean, gone: () => boolean) {
  const all = [...root.querySelectorAll<HTMLElement>('.pn-diagram')];
  if (!all.length) return;
  const { default: mermaid } = await import('mermaid');
  mermaid.initialize({ startOnLoad: false, securityLevel: 'strict', theme: dark ? 'dark' : 'default', fontFamily: 'inherit', suppressErrorRendering: true });
  for (const el of all) {
    if (gone()) return;
    const code = el.textContent ?? '';
    try {
      const { svg } = await mermaid.render(`pn-diagram-${++diagrams}`, code);
      if (!gone()) el.innerHTML = svg;
    } catch (e) {
      const p = document.createElement('p');
      p.className = 'pn-diagram-error';
      p.textContent = `This diagram has a mistake: ${(e as Error).message.split('\n').slice(0, 4).join('\n')}`;
      if (!gone()) el.append(p);
    }
  }
}

/** Formulas and colored code. Both write their own HTML from plain text. */
async function finish(root: HTMLElement, gone: () => boolean) {
  const math = root.querySelectorAll<HTMLElement>('.pn-math');
  const code = root.querySelectorAll<HTMLElement>('.pn-code code[data-lang]');
  if (math.length) {
    const { default: katex } = await import('katex');
    await import('katex/dist/katex.min.css');
    if (gone()) return;
    for (const el of math) katex.render(el.textContent ?? '', el, { displayMode: el.tagName === 'DIV' || el.classList.contains('pn-wide'), throwOnError: false, trust: false, maxSize: 20, maxExpand: 500 });
  }
  if (code.length) {
    const { default: hljs } = await import('highlight.js/lib/common');
    if (gone()) return;
    for (const el of code) {
      const text = el.textContent ?? '';
      if (text.length < 100_000 && hljs.getLanguage(el.dataset.lang!)) el.innerHTML = hljs.highlight(text, { language: el.dataset.lang!, ignoreIllegals: true }).value;
    }
  }
}

/** A note as it reads. */
export const NoteView = memo(function NoteView({
  body,
  context,
  dark,
  onOpen,
  onTag,
  onToggle,
}: {
  body: string;
  context: RenderContext;
  dark: boolean;
  onOpen: (target: string, heading: string) => void;
  onTag?: (tag: string) => void;
  onToggle?: (nth: number, total: number) => void;
}) {
  const ref = useRef<HTMLDivElement>(null);
  const { html, tasks } = useMemo(() => renderNote(body, context), [body, context]);
  useEffect(() => {
    const el = ref.current!;
    let gone = false;
    el.innerHTML = html;
    void drawDiagrams(el, dark, () => gone);
    void finish(el, () => gone);
    return () => {
      gone = true;
    };
  }, [html, dark]);

  const act = (e: React.MouseEvent | React.KeyboardEvent) => {
    const t = e.target as HTMLElement;
    const box = t.closest<HTMLInputElement>('input[data-task]');
    if (box) {
      e.preventDefault();
      onToggle?.(Number(box.dataset.task), tasks);
      return;
    }
    const a = t.closest('a');
    if (!a || a.hasAttribute('href')) return;
    e.preventDefault();
    if (a.dataset.jump !== undefined) {
      const foot = [...ref.current!.querySelectorAll<HTMLElement>('[data-foot]')].find((p) => p.dataset.foot === a.dataset.jump);
      foot?.scrollIntoView({ behavior: 'smooth', block: 'center' });
    } else if (a.dataset.tag) onTag?.(a.dataset.tag);
    else if (a.dataset.note !== undefined) {
      const heading = a.dataset.heading ?? '';
      if (a.dataset.note) onOpen(a.dataset.note, heading);
      else scrollToHeading(ref.current!, heading);
    }
  };
  return <div ref={ref} className="pn-text" onClick={act} />;
});

/** `heading` is its text or its number. */
export function scrollToHeading(root: HTMLElement, heading: string | number) {
  const all = [...root.querySelectorAll<HTMLElement>('[data-h]')];
  const el = typeof heading === 'number' ? all[heading] : all.find((h) => h.textContent?.trim().toLowerCase() === heading.trim().toLowerCase());
  el?.scrollIntoView({ behavior: 'smooth', block: 'start' });
}
