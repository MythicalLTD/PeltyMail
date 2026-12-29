import { Component, createRef, useEffect, useRef, type ReactNode } from 'react';

const EASE = 'cubic-bezier(0.22, 1, 0.36, 1)';
export const calm = () => window.matchMedia('(prefers-reduced-motion: reduce)').matches;

interface Props {
  /** Changes whenever rows come, go or trade places. */
  ids: string;
  /** A different list altogether (another folder): shown as is. */
  list: string;
  /** Lets what follows the list glide along while rows open or close. */
  resize?: boolean;
  className?: string;
  children: ReactNode;
}
interface Before {
  height: number;
  rows: Map<string, { el: HTMLElement; top: number; left: number; width: number; height: number; visible: boolean }>;
}

/**
 * Animates its `[data-row]` descendants: rows that leave fade out, and the others glide to
 * their new place. A class, because only getSnapshotBeforeUpdate sees the old positions.
 */
export class ListMotion extends Component<Props> {
  ref = createRef<HTMLDivElement>();

  rows() {
    return [...(this.ref.current?.querySelectorAll<HTMLElement>('[data-row]') ?? [])];
  }

  getSnapshotBeforeUpdate(prev: Props): Before | null {
    const box = this.ref.current;
    if (!box || prev.ids === this.props.ids || prev.list !== this.props.list || calm()) return null;
    const base = box.getBoundingClientRect();
    const rows: Before['rows'] = new Map();
    for (const el of this.rows()) {
      const r = el.getBoundingClientRect();
      rows.set(el.dataset.row!, { el, top: r.top - base.top, left: r.left - base.left, width: r.width, height: r.height, visible: r.bottom > 0 && r.top < window.innerHeight });
    }
    return { height: base.height, rows };
  }

  componentDidUpdate(_p: Props, _s: unknown, before: Before | null) {
    const box = this.ref.current;
    if (!before || !box) return;
    const base = box.getBoundingClientRect();
    const old = new Map(before.rows);
    const now = this.rows().map((el) => ({ el, r: el.getBoundingClientRect() }));
    for (const { el, r } of now) {
      const was = old.get(el.dataset.row!);
      old.delete(el.dataset.row!);
      if (!was) {
        if (this.props.resize) el.animate([{ opacity: 0, transform: 'translateY(-6px)' }, { opacity: 1, transform: 'none' }], { duration: 320, easing: EASE });
        continue;
      }
      const dy = was.top - (r.top - base.top);
      const seen = was.visible || (r.bottom > 0 && r.top < window.innerHeight);
      if (seen && Math.abs(dy) > 1) el.animate([{ transform: `translateY(${dy}px)` }, { transform: 'none' }], { duration: 380, easing: EASE });
    }
    for (const was of old.values()) {
      if (!was.visible) continue;
      const ghost = was.el.cloneNode(true) as HTMLElement;
      ghost.removeAttribute('data-row');
      ghost.setAttribute('aria-hidden', 'true');
      ghost.inert = true;
      ghost.style.cssText += `;position:absolute;margin:0;top:${was.top}px;left:${was.left}px;width:${was.width}px;height:${was.height}px;pointer-events:none;animation:none;z-index:0;`;
      box.append(ghost);
      const a = ghost.animate([{ opacity: 1, transform: 'none' }, { opacity: 0, transform: this.props.resize ? 'translateY(-6px)' : 'scale(0.97)' }], { duration: 200, easing: 'ease-out', fill: 'forwards' });
      a.onfinish = a.oncancel = () => ghost.remove();
    }
    if (this.props.resize && Math.abs(before.height - base.height) > 1)
      box.animate(
        [
          { height: `${before.height}px`, overflow: 'clip' },
          { height: `${base.height}px`, overflow: 'clip' },
        ],
        { duration: 340, easing: EASE },
      );
  }

  render() {
    return (
      <div ref={this.ref} className={this.props.className} style={{ position: 'relative' }}>
        {this.props.children}
      </div>
    );
  }
}

/** A number that gives a small bump when it changes. */
export function Count({ children }: { children: number }) {
  const ref = useRef<HTMLSpanElement>(null);
  const last = useRef(children);
  useEffect(() => {
    if (last.current === children) return;
    const up = children > last.current;
    last.current = children;
    if (!calm()) ref.current?.animate([{ transform: `translateY(${up ? 5 : -5}px)`, opacity: 0.2 }, { transform: 'none', opacity: 1 }], { duration: 320, easing: EASE });
  }, [children]);
  return (
    <span ref={ref} className="pm-count">
      {children}
    </span>
  );
}

/** Slides an element in when `value` changes: from the right when it grows, else the left. */
export function useSlide<T extends HTMLElement>(value: number) {
  const ref = useRef<T>(null);
  const last = useRef(value);
  useEffect(() => {
    if (last.current === value) return;
    const x = value > last.current ? 28 : -28;
    last.current = value;
    if (!calm()) ref.current?.animate([{ transform: `translateX(${x}px)`, opacity: 0 }, { transform: 'none', opacity: 1 }], { duration: 380, easing: EASE });
  }, [value]);
  return ref;
}

let lastActive: { path: string; top: number } | null = null;

/** The sidebar's highlight glides from the old entry to the new one, also across pages. */
export function useGlidingHighlight(where: string) {
  const ref = useRef<HTMLElement>(null);
  // Measured at the press: folders load, open and scroll after the highlight was last placed.
  useEffect(() => {
    const nav = ref.current;
    if (!nav) return;
    const measure = () => {
      const on = nav.querySelector('.pm-navitem[data-active="true"]');
      if (!on) return;
      const [n, r] = [nav.getBoundingClientRect(), on.getBoundingClientRect()];
      lastActive = { path: where, top: r.top - n.top };
    };
    nav.addEventListener('pointerdown', measure, true);
    return () => nav.removeEventListener('pointerdown', measure, true);
  }, [where]);
  useEffect(() => {
    const nav = ref.current;
    const on = nav?.querySelector<HTMLElement>('.pm-navitem[data-active="true"]');
    if (!nav || !on) return;
    const [n, r] = [nav.getBoundingClientRect(), on.getBoundingClientRect()];
    const to = { path: where, top: r.top - n.top, left: r.left - n.left, width: r.width, height: r.height };
    const from = lastActive;
    lastActive = to;
    if (!from || from.path === where || Math.abs(from.top - to.top) < 2 || calm()) return;
    const glide = document.createElement('div');
    glide.className = 'pm-nav-glide';
    glide.setAttribute('aria-hidden', 'true');
    glide.style.cssText = `top:${to.top}px;left:${to.left}px;width:${to.width}px;height:${to.height}px;`;
    nav.append(glide);
    on.dataset.gliding = '';
    const end = () => {
      glide.remove();
      delete on.dataset.gliding;
    };
    const a = glide.animate([{ transform: `translateY(${from.top - to.top}px)` }, { transform: 'none' }], { duration: 360, easing: EASE });
    a.onfinish = a.oncancel = end;
    return () => {
      a.cancel();
      end();
    };
  }, [where]);
  return ref;
}
