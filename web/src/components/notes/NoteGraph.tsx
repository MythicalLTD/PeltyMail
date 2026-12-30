import { useEffect, useMemo, useRef } from 'react';
import { useMantineColorScheme } from '@mantine/core';
import { type Note, resolver } from '../../lib/notes';
import { parseNote } from '../../lib/noteText';

interface Dot {
  id: string;
  label: string;
  kind: 'note' | 'tag' | 'missing';
  x: number;
  y: number;
  vx: number;
  vy: number;
  links: number;
}

function collect(notes: Map<string, Note>, tags: boolean, focus?: string) {
  const find = resolver(notes);
  const dots = new Map<string, Dot>();
  const lines = new Map<string, [string, string]>();
  const dot = (id: string, label: string, kind: Dot['kind']) => {
    if (!dots.has(id)) dots.set(id, { id, label, kind, x: 0, y: 0, vx: 0, vy: 0, links: 0 });
  };
  const line = (a: string, b: string) => {
    if (a !== b) lines.set(a < b ? `${a} ${b}` : `${b} ${a}`, [a, b]);
  };
  for (const n of notes.values()) {
    if (n.trashed) continue;
    dot(n.key, n.title, 'note');
    const parts = parseNote(n);
    for (const l of parts.links) {
      const to = find(l.target);
      if (to) {
        dot(to.key, to.title, 'note');
        line(n.key, to.key);
      } else if (!l.embed) {
        const id = `?${l.target.toLowerCase()}`;
        dot(id, l.target, 'missing');
        line(n.key, id);
      }
    }
    if (tags) {
      for (const tag of parts.tags) {
        dot(`#${tag}`, `#${tag}`, 'tag');
        line(n.key, `#${tag}`);
      }
    }
  }
  if (focus) {
    const near = new Set([focus]);
    for (const [a, b] of lines.values()) {
      if (a === focus) near.add(b);
      if (b === focus) near.add(a);
    }
    for (const id of dots.keys()) if (!near.has(id)) dots.delete(id);
    for (const [k, [a, b]] of lines) if (!near.has(a) || !near.has(b)) lines.delete(k);
  }
  for (const [a, b] of lines.values()) {
    dots.get(a)!.links++;
    dots.get(b)!.links++;
  }
  return { dots: [...dots.values()], lines: [...lines.values()].map(([a, b]) => [dots.get(a)!, dots.get(b)!] as const) };
}

/** Notes push each other away and links pull them together, until it settles. */
export function NoteGraph({ notes, tags = false, focus, find = '', onOpen }: {
  notes: Map<string, Note>;
  tags?: boolean;
  /** Only this note and those around it. */
  focus?: string;
  find?: string;
  onOpen: (id: string) => void;
}) {
  const canvas = useRef<HTMLCanvasElement>(null);
  const { colorScheme } = useMantineColorScheme();
  const places = useRef(new Map<string, { x: number; y: number }>());
  const view = useRef({ x: 0, y: 0, k: 1, moved: false });
  const open = useRef(onOpen);
  open.current = onOpen;
  const needle = useRef(find);
  const redraw = useRef<() => void>(() => {});
  const shape = useMemo(() => collect(notes, tags, focus), [notes, tags, focus]);

  useEffect(() => {
    needle.current = find.trim().toLowerCase();
    redraw.current();
  }, [find]);

  useEffect(() => {
    const c = canvas.current!;
    const g = c.getContext('2d')!;
    const { dots, lines } = shape;
    const css = getComputedStyle(c);
    const color = (n: string) => css.getPropertyValue(n).trim();
    const [text, soft, accent] = [color('--pm-text'), color('--pm-text-3'), color('--pm-accent')];
    const v = view.current;
    dots.forEach((d, i) => {
      const old = places.current.get(d.id);
      const r = 14 * Math.sqrt(i + 1);
      const a = i * 2.39996;
      d.x = old?.x ?? Math.cos(a) * r;
      d.y = old?.y ?? Math.sin(a) * r;
    });
    let heat = [...dots].some((d) => !places.current.has(d.id)) ? 1 : 0.15;
    let frame = 0;
    let hover: Dot | null = null;
    let held: Dot | null = null;
    const radius = (d: Dot) => (focus === d.id ? 7 : 4) + Math.min(8, Math.sqrt(d.links) * 1.6);

    const step = () => {
      // far notes hardly matter, so each one looks only at the cells around it
      const CELL = 160;
      const cells = new Map<string, Dot[]>();
      for (const d of dots) {
        const k = `${Math.floor(d.x / CELL)},${Math.floor(d.y / CELL)}`;
        const cell = cells.get(k);
        if (cell) cell.push(d);
        else cells.set(k, [d]);
      }
      for (const d of dots) {
        const [cx, cy] = [Math.floor(d.x / CELL), Math.floor(d.y / CELL)];
        for (let i = -1; i <= 1; i++) {
          for (let j = -1; j <= 1; j++) {
            for (const o of cells.get(`${cx + i},${cy + j}`) ?? []) {
              if (o === d) continue;
              const [dx, dy] = [d.x - o.x || 0.1, d.y - o.y || 0.1];
              const f = 900 / Math.max(60, dx * dx + dy * dy);
              d.vx += dx * f * 0.06;
              d.vy += dy * f * 0.06;
            }
          }
        }
        d.vx -= d.x * 0.004;
        d.vy -= d.y * 0.004;
      }
      for (const [a, b] of lines) {
        const [dx, dy] = [b.x - a.x, b.y - a.y];
        const dist = Math.hypot(dx, dy) || 1;
        const f = ((dist - 80) / dist) * 0.05;
        a.vx += dx * f;
        a.vy += dy * f;
        b.vx -= dx * f;
        b.vy -= dy * f;
      }
      for (const d of dots) {
        if (d !== held) {
          d.x += Math.max(-20, Math.min(20, d.vx * heat));
          d.y += Math.max(-20, Math.min(20, d.vy * heat));
        }
        d.vx *= 0.6;
        d.vy *= 0.6;
        places.current.set(d.id, { x: d.x, y: d.y });
      }
      heat *= 0.985;
    };

    const draw = () => {
      const [w, h] = [c.clientWidth, c.clientHeight];
      const dpr = window.devicePixelRatio || 1;
      if (c.width !== Math.round(w * dpr) || c.height !== Math.round(h * dpr)) {
        c.width = Math.round(w * dpr);
        c.height = Math.round(h * dpr);
      }
      if (!v.moved && dots.length > 1) {
        // everything fits until someone moves it
        const xs = dots.map((d) => Math.abs(d.x));
        const ys = dots.map((d) => Math.abs(d.y));
        v.k = Math.min(focus ? 1 : 1.6, (w / 2 - 50) / Math.max(1, Math.max(...xs)), (h / 2 - 30) / Math.max(1, Math.max(...ys)));
      }
      g.setTransform(dpr, 0, 0, dpr, 0, 0);
      g.clearRect(0, 0, w, h);
      g.translate(w / 2 + v.x, h / 2 + v.y);
      g.scale(v.k, v.k);
      const near = new Set<Dot>();
      if (hover) for (const [a, b] of lines) if (a === hover || b === hover) near.add(a).add(b);
      const q = needle.current;
      const on = (d: Dot) => (hover ? d === hover || near.has(d) : !q || d.label.toLowerCase().includes(q));
      g.lineWidth = 1 / v.k;
      for (const [a, b] of lines) {
        const mine = hover && (a === hover || b === hover);
        g.globalAlpha = mine ? 1 : hover || q ? 0.15 : 0.5;
        g.strokeStyle = mine ? accent : soft;
        g.beginPath();
        g.moveTo(a.x, a.y);
        g.lineTo(b.x, b.y);
        g.stroke();
      }
      const size = 11 / v.k;
      g.font = `${size}px Inter Variable, system-ui, sans-serif`;
      g.textAlign = 'center';
      for (const d of dots) {
        g.globalAlpha = on(d) ? 1 : 0.2;
        g.beginPath();
        g.arc(d.x, d.y, radius(d), 0, Math.PI * 2);
        if (d.kind === 'missing') {
          g.strokeStyle = soft;
          g.stroke();
        } else {
          g.fillStyle = d.id === focus || d === hover ? accent : d.kind === 'tag' ? '#30b06a' : soft;
          g.fill();
        }
        if (focus || v.k > 0.9 || dots.length < 40 || d === hover || near.has(d) || (q && on(d))) {
          g.fillStyle = text;
          g.fillText(d.label.length > 28 ? `${d.label.slice(0, 27)}…` : d.label, d.x, d.y + radius(d) + size * 1.2);
        }
      }
      g.globalAlpha = 1;
    };
    redraw.current = () => {
      if (!frame) frame = requestAnimationFrame(loop);
    };
    const loop = () => {
      frame = 0;
      if (heat > 0.02 || held) {
        for (let i = 0; i < (dots.length < 400 ? 2 : 1); i++) step();
        redraw.current();
      }
      draw();
    };
    // the first picture is nearly settled already
    if (heat === 1) for (let i = 0; i < Math.min(120, 40_000 / Math.max(1, dots.length)); i++) step();
    redraw.current();

    const at = (e: { clientX: number; clientY: number }) => {
      const r = c.getBoundingClientRect();
      return { x: (e.clientX - r.left - r.width / 2 - v.x) / v.k, y: (e.clientY - r.top - r.height / 2 - v.y) / v.k };
    };
    const pick = (e: PointerEvent) => {
      const p = at(e);
      let best: Dot | null = null;
      let min = Infinity;
      for (const d of dots) {
        const dist = Math.hypot(d.x - p.x, d.y - p.y);
        if (dist < radius(d) + (e.pointerType === 'touch' ? 16 : 6) / v.k && dist < min) [best, min] = [d, dist];
      }
      return best;
    };
    const fingers = new Map<number, PointerEvent>();
    let last = { x: 0, y: 0, far: 0, gap: 0 };
    const zoom = (f: number, cx: number, cy: number) => {
      const k = Math.max(0.08, Math.min(5, v.k * f));
      const r = c.getBoundingClientRect();
      const [px, py] = [cx - r.left - r.width / 2, cy - r.top - r.height / 2];
      v.x = px - ((px - v.x) * k) / v.k;
      v.y = py - ((py - v.y) * k) / v.k;
      v.k = k;
      v.moved = true;
      redraw.current();
    };
    const down = (e: PointerEvent) => {
      c.setPointerCapture(e.pointerId);
      fingers.set(e.pointerId, e);
      held = fingers.size === 1 ? pick(e) : null;
      last = { x: e.clientX, y: e.clientY, far: fingers.size > 1 ? 99 : 0, gap: 0 };
    };
    const move = (e: PointerEvent) => {
      if (!fingers.has(e.pointerId)) {
        const h = pick(e);
        if (h !== hover) {
          hover = h;
          c.style.cursor = h ? 'pointer' : 'grab';
          redraw.current();
        }
        return;
      }
      fingers.set(e.pointerId, e);
      if (fingers.size === 2) {
        const [a, b] = [...fingers.values()] as [PointerEvent, PointerEvent];
        const gap = Math.hypot(a.clientX - b.clientX, a.clientY - b.clientY);
        if (last.gap) zoom(gap / last.gap, (a.clientX + b.clientX) / 2, (a.clientY + b.clientY) / 2);
        last.gap = gap;
        return;
      }
      last.far += Math.abs(e.clientX - last.x) + Math.abs(e.clientY - last.y);
      if (held && last.far > 4) {
        const p = at(e);
        held.x = p.x;
        held.y = p.y;
        heat = Math.max(heat, 0.3);
      } else if (!held) {
        v.x += e.clientX - last.x;
        v.y += e.clientY - last.y;
        v.moved = true;
      }
      last.x = e.clientX;
      last.y = e.clientY;
      redraw.current();
    };
    const up = (e: PointerEvent) => {
      fingers.delete(e.pointerId);
      if (held && last.far <= 4 && e.type === 'pointerup') open.current(held.id);
      held = null;
    };
    const wheel = (e: WheelEvent) => {
      e.preventDefault();
      zoom(Math.exp(-e.deltaY * (e.ctrlKey ? 0.01 : 0.0015)), e.clientX, e.clientY);
    };
    const size = new ResizeObserver(() => redraw.current());
    size.observe(c);
    c.addEventListener('pointerdown', down);
    c.addEventListener('pointermove', move);
    c.addEventListener('pointerup', up);
    c.addEventListener('pointercancel', up);
    c.addEventListener('wheel', wheel, { passive: false });
    return () => {
      cancelAnimationFrame(frame);
      size.disconnect();
      c.removeEventListener('pointerdown', down);
      c.removeEventListener('pointermove', move);
      c.removeEventListener('pointerup', up);
      c.removeEventListener('pointercancel', up);
      c.removeEventListener('wheel', wheel);
    };
  }, [shape, focus, colorScheme]);

  return <canvas ref={canvas} className="pn-graph" role="img" aria-label={`${shape.dots.length} notes and tags, ${shape.lines.length} links`} />;
}
