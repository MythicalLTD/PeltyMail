import { useEffect, useMemo, useRef, useState } from 'react';
import { createPortal } from 'react-dom';
import { ActionIcon } from '@mantine/core';
import { IconChevronLeft, IconChevronRight, IconX } from '@tabler/icons-react';
import { type Look, lookAttrs } from '../../lib/noteLook';
import type { RenderContext } from '../../lib/noteRender';
import { slides } from '../../lib/noteText';
import { NoteView } from './NoteView';

/** A note as a presentation: `---` starts the next slide. */
export function NoteSlides({ body, context, dark, look, onClose }: { body: string; context: RenderContext; dark: boolean; look: Look; onClose: () => void }) {
  const all = useMemo(() => slides(body), [body]);
  const [at, setAt] = useState(0);
  const el = useRef<HTMLDivElement>(null);
  const close = useRef(onClose);
  close.current = onClose;
  const go = (by: number) => setAt((n) => Math.max(0, Math.min(all.length - 1, n + by)));

  useEffect(() => {
    const box = el.current!;
    box.focus();
    let full = false;
    // phones without full screen just fill the page
    void box.requestFullscreen?.().then(() => (full = true), () => {});
    const left = () => {
      if (full && !document.fullscreenElement) close.current();
    };
    document.addEventListener('fullscreenchange', left);
    return () => {
      document.removeEventListener('fullscreenchange', left);
      if (document.fullscreenElement) void document.exitFullscreen().catch(() => {});
    };
  }, []);

  const start = useRef(0);
  return createPortal(
    <div
      ref={el}
      className="pn-paper pn-slides"
      {...lookAttrs(look)}
      tabIndex={-1}
      role="dialog"
      aria-label="Presentation"
      onKeyDown={(e) => {
        if (['ArrowRight', 'ArrowDown', 'PageDown', ' ', 'Enter'].includes(e.key)) go(1);
        else if (['ArrowLeft', 'ArrowUp', 'PageUp', 'Backspace'].includes(e.key)) go(-1);
        else if (e.key === 'Home') setAt(0);
        else if (e.key === 'End') setAt(all.length - 1);
        else if (e.key === 'Escape') onClose();
        else return;
        e.preventDefault();
        e.stopPropagation();
      }}
      onTouchStart={(e) => {
        start.current = e.touches[0]!.clientX;
      }}
      onTouchEnd={(e) => {
        const by = e.changedTouches[0]!.clientX - start.current;
        if (Math.abs(by) > 60) go(by < 0 ? 1 : -1);
      }}
    >
      <div className="pn-slide" key={at}>
        <NoteView body={all[at] ?? ''} context={context} dark={dark} onOpen={() => {}} />
      </div>
      <nav>
        <ActionIcon variant="subtle" color="gray" size={36} aria-label="Previous slide" disabled={at === 0} onClick={() => go(-1)}><IconChevronLeft size={20} /></ActionIcon>
        <span role="status">{at + 1} / {all.length}</span>
        <ActionIcon variant="subtle" color="gray" size={36} aria-label="Next slide" disabled={at === all.length - 1} onClick={() => go(1)}><IconChevronRight size={20} /></ActionIcon>
        <ActionIcon variant="subtle" color="gray" size={36} aria-label="End the presentation" onClick={onClose}><IconX size={19} /></ActionIcon>
      </nav>
    </div>,
    document.body,
  );
}
