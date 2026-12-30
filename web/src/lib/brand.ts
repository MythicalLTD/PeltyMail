import { useEffect, useMemo } from 'react';
import type { SetupStatus } from './api';
import { useStatus } from '../hooks/data';

export type Brand = {
  name: string;
  shortName: string;
  description: string;
  accent: string;
  logoLight: string;
  logoDark: string;
  favicon: string;
  icon: string;
  hasCustomLogoLight: boolean;
  hasCustomLogoDark: boolean;
};

const DEFAULTS: Brand = {
  name: 'PeltyMail',
  shortName: 'PeltyMail',
  description: 'Your self-hosted inbox for every address.',
  accent: '#0a84ff',
  logoLight: '/brand/logo-mono-light.png',
  logoDark: '/brand/logo-mono-dark.png',
  favicon: '/icons/favicon-64.png',
  icon: '/icons/icon-192.png',
  hasCustomLogoLight: false,
  hasCustomLogoDark: false,
};

function onAccent(hex: string): string {
  const h = hex.replace('#', '');
  const full =
    h.length === 3
      ? h
          .split('')
          .map((c) => c + c)
          .join('')
      : h;
  if (full.length !== 6) return '#ffffff';
  const r = parseInt(full.slice(0, 2), 16) / 255;
  const g = parseInt(full.slice(2, 4), 16) / 255;
  const b = parseInt(full.slice(4, 6), 16) / 255;
  const lum = 0.2126 * r + 0.7152 * g + 0.0722 * b;
  return lum > 0.55 ? '#0b0b0f' : '#ffffff';
}

function setMeta(name: string, content: string) {
  let el = document.querySelector(`meta[name="${name}"]`) as HTMLMetaElement | null;
  if (!el) {
    el = document.createElement('meta');
    el.name = name;
    document.head.appendChild(el);
  }
  el.content = content;
}

function setLink(rel: string, href: string, type?: string) {
  let el = document.querySelector(`link[rel="${rel}"]`) as HTMLLinkElement | null;
  if (!el) {
    el = document.createElement('link');
    el.rel = rel;
    document.head.appendChild(el);
  }
  if (type) el.type = type;
  el.href = href;
}

export function brandFromStatus(status: SetupStatus | undefined): Brand {
  if (!status) return DEFAULTS;
  const a = status.assets;
  return {
    name: status.app_name || DEFAULTS.name,
    shortName: status.short_name || status.app_name || DEFAULTS.shortName,
    description: status.description || DEFAULTS.description,
    accent: status.accent || DEFAULTS.accent,
    logoLight: a?.logo_light ? `/api/branding/logo-light?v=${a.logo_light}` : DEFAULTS.logoLight,
    logoDark: a?.logo_dark ? `/api/branding/logo-dark?v=${a.logo_dark}` : DEFAULTS.logoDark,
    favicon: a?.favicon ? `/api/branding/favicon?v=${a.favicon}` : DEFAULTS.favicon,
    icon: a?.icon ? `/api/branding/icon?v=${a.icon}` : DEFAULTS.icon,
    hasCustomLogoLight: !!a?.logo_light,
    hasCustomLogoDark: !!a?.logo_dark,
  };
}

/** Apply document chrome from brand (title, meta, favicon, accent CSS vars). */
export function applyBrand(brand: Brand) {
  document.title = brand.name;
  setMeta('description', brand.description);
  setMeta('apple-mobile-web-app-title', brand.shortName);
  setMeta('theme-color', brand.accent);
  setLink('icon', brand.favicon, 'image/png');
  setLink('apple-touch-icon', brand.icon);
  const root = document.documentElement;
  // signed in, the color picked in Appearance counts (see Backdrop)
  if (root.dataset.ownAccent) return;
  root.style.setProperty('--pm-accent', brand.accent);
  root.style.setProperty('--pm-on-accent', onAccent(brand.accent));
  root.style.setProperty('--pm-nav-icon', brand.accent);
}

/** Resolved instance brand from `/setup/status`. */
export function useBrand(): Brand {
  const { data } = useStatus();
  const brand = useMemo(() => brandFromStatus(data), [data]);
  useEffect(() => {
    applyBrand(brand);
  }, [brand]);
  return brand;
}

/** Convenience alias for copy. */
export function useAppName(): string {
  return useBrand().name;
}
