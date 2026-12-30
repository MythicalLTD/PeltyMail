import { useEffect } from 'react';
import { useQuery } from '@tanstack/react-query';
import { applyAccent } from '../lib/accents';
import { api, type Background, type LookStyle, type Prefs } from '../lib/api';
import { useMe } from '../hooks/data';

const CACHE = 'pm-look';

interface Look {
  background: Background;
  style: LookStyle;
  glassAmount: number;
  bgDim: number;
  bgVersion: number | null;
  accent: string;
}

// Storage keys of one-time look migrations. The values are kept as-is: changing them
// would re-run the migrations and reset everyone's chosen look.
const FLAT_MIGRATE = 'pm-look-icloud-v1';
const FLAT_PREFS = 'pm-look-icloud-prefs';
// One-time: 'simple' was the auto-applied default before Floating became the default.
const FLOAT_PREFS = 'pm-look-float-v1';

function cached(): Look {
  try {
    // One-time: move off the old liquid-glass default to flat materials.
    if (!localStorage.getItem(FLAT_MIGRATE)) {
      localStorage.setItem(FLAT_MIGRATE, '1');
      const flat: Look = { background: 'none', style: 'float', glassAmount: 0, bgDim: 55, bgVersion: null, accent: 'blue' };
      localStorage.setItem(CACHE, JSON.stringify(flat));
      return flat;
    }
    const v = JSON.parse(localStorage.getItem(CACHE) || 'null');
    if (v && typeof v.background === 'string') {
      return {
        ...v,
        style: v.style ?? (v.glass === false ? 'solid' : 'float'),
        glassAmount: typeof v.glassAmount === 'number' ? v.glassAmount : 0,
        bgDim: typeof v.bgDim === 'number' ? v.bgDim : 55,
        accent: typeof v.accent === 'string' ? v.accent : 'blue',
      };
    }
  } catch {
    /* ignore */
  }
  return { background: 'none', style: 'float', glassAmount: 0, bgDim: 55, bgVersion: null, accent: 'blue' };
}

/** Applies a look immediately (used by Settings for instant preview). */
export function applyLook(look: Partial<Look>) {
  const next = { ...cached(), ...look };
  next.glassAmount = Math.max(0, Math.min(100, next.glassAmount ?? 55));
  next.bgDim = Math.max(0, Math.min(100, next.bgDim ?? 55));
  try {
    localStorage.setItem(CACHE, JSON.stringify(next));
  } catch {
    /* private mode */
  }
  const root = document.documentElement;
  // Floating is opaque cards, never liquid glass.
  root.dataset.glass = next.style === 'glass' ? 'on' : 'off';
  root.dataset.style = next.style === 'float' ? 'float' : next.style === 'simple' ? 'simple' : next.style;
  root.dataset.bg = next.style === 'float' || next.style === 'simple' ? 'none' : next.background;
  const t = next.style === 'glass' ? next.glassAmount / 100 : 0;
  const d = next.bgDim / 100;
  root.style.setProperty('--pm-frost', String(t));
  root.style.setProperty('--pm-glass-blur', `${(t * 28).toFixed(1)}px`);
  root.style.setProperty('--pm-glass-sat', `${(100 + t * 90).toFixed(0)}%`);
  // 0 = vivid, 1 = quiet: overlay opacity + a touch of photo blur
  root.style.setProperty('--pm-bg-dim', (0.12 + d * 0.72).toFixed(3));
  root.style.setProperty('--pm-bg-photo-blur', `${(2 + d * 8).toFixed(1)}px`);
  root.style.setProperty('--pm-bg-photo-sat', (1.05 - d * 0.45).toFixed(2));
  applyAccent(next.accent);
  window.dispatchEvent(new Event('pm-look'));
}

// apply before first paint
if (document.body) applyLook({});
else document.addEventListener('DOMContentLoaded', () => applyLook({}));

/**
 * The layer behind the whole app: a monochrome scene (mesh, aurora, grain, dots) or your own
 * picture. With glass on, bars, buttons and sheets floating over content become frosted.
 */
export function Backdrop() {
  // these queries fail quietly when signed out; the cached look is used then
  const { data: me } = useMe();
  const { data: prefs } = useQuery({ queryKey: ['prefs'], queryFn: () => api.get<Prefs>('/prefs'), enabled: !!me, staleTime: 60_000 });

  useEffect(() => {
    if (me) document.documentElement.dataset.ownAccent = '1';
    else delete document.documentElement.dataset.ownAccent;
  }, [me]);

  useEffect(() => {
    if (!prefs) return;
    const needsPrefsMigrate =
      prefs.style === 'glass' && typeof localStorage !== 'undefined' && !localStorage.getItem(FLAT_PREFS);
    if (needsPrefsMigrate) {
      localStorage.setItem(FLAT_PREFS, '1');
      api.put('/prefs', { style: 'float', background: 'none', glass_amount: 0 }).catch(() => {});
      applyLook({
        background: 'none',
        style: 'float',
        glassAmount: 0,
        bgDim: prefs.bg_dim ?? 55,
        bgVersion: me?.background ?? null,
        accent: prefs.accent ?? 'blue',
      });
      return;
    }
    if (prefs.style === 'simple' && typeof localStorage !== 'undefined' && !localStorage.getItem(FLOAT_PREFS)) {
      localStorage.setItem(FLOAT_PREFS, '1');
      api.put('/prefs', { style: 'float' }).catch(() => {});
      applyLook({
        background: 'none',
        style: 'float',
        glassAmount: 0,
        bgDim: prefs.bg_dim ?? 55,
        bgVersion: me?.background ?? null,
        accent: prefs.accent ?? 'blue',
      });
      return;
    }
    if (typeof localStorage !== 'undefined') localStorage.setItem(FLOAT_PREFS, '1');
    applyLook({
      background: prefs.background,
      style: prefs.style,
      glassAmount: prefs.glass_amount ?? 0,
      bgDim: prefs.bg_dim ?? 55,
      bgVersion: me?.background ?? null,
      accent: prefs.accent ?? 'blue',
    });
  }, [prefs, me?.background]);

  const look = prefs
    ? {
        background: prefs.background,
        style: prefs.style,
        glassAmount: prefs.glass_amount ?? 55,
        bgDim: prefs.bg_dim ?? 55,
        bgVersion: me?.background ?? null,
        accent: prefs.accent ?? 'blue',
      }
    : cached();
  const bg = look.background;
  if (bg === 'none' || look.style === 'simple') return null;

  return <Scene bg={bg} photo={bg === 'custom' && look.bgVersion ? `/api/me/background?v=${look.bgVersion}` : undefined} />;
}

export function Scene({ bg, photo }: { bg: Background; photo?: string }) {
  if (bg === 'none') return null;
  return (
    <div className="pm-backdrop" data-bg={bg} aria-hidden>
      {photo ? <div className="pm-bd-photo" style={{ backgroundImage: `url(${photo})` }} /> : null}
      {(bg === 'mesh' || bg === 'aurora') && (
        <>
          <span className="pm-bd-blob b1" />
          <span className="pm-bd-blob b2" />
          <span className="pm-bd-blob b3" />
          <span className="pm-bd-blob b4" />
        </>
      )}
      {bg === 'dots' && <span className="pm-bd-dots" />}
      <span className="pm-bd-grain" />
      <span className="pm-bd-scrim" />
    </div>
  );
}
