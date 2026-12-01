/** Accent swatches for Appearance. Each id maps to light/dark system blues-style hues. */

export type AccentId = 'blue' | 'teal' | 'green' | 'orange' | 'pink' | 'purple' | 'red' | 'graphite';

export interface Accent {
  id: AccentId;
  label: string;
  /** Preview chip (works on both themes) */
  swatch: string;
  dark: string;
  light: string;
}

export const ACCENTS: Accent[] = [
  { id: 'blue', label: 'Blue', swatch: '#0a84ff', dark: '#0a84ff', light: '#007aff' },
  { id: 'teal', label: 'Teal', swatch: '#64d2ff', dark: '#64d2ff', light: '#00c7be' },
  { id: 'green', label: 'Green', swatch: '#30d158', dark: '#30d158', light: '#34c759' },
  { id: 'orange', label: 'Orange', swatch: '#ff9f0a', dark: '#ff9f0a', light: '#ff9500' },
  { id: 'pink', label: 'Pink', swatch: '#ff375f', dark: '#ff375f', light: '#ff2d55' },
  { id: 'purple', label: 'Purple', swatch: '#bf5af2', dark: '#bf5af2', light: '#af52de' },
  { id: 'red', label: 'Red', swatch: '#ff453a', dark: '#ff453a', light: '#ff3b30' },
  { id: 'graphite', label: 'Graphite', swatch: '#8e8e93', dark: '#98989d', light: '#636366' },
];

export const ACCENT_IDS = ACCENTS.map((a) => a.id);

export function resolveAccent(id: string | null | undefined): Accent {
  return ACCENTS.find((a) => a.id === id) ?? ACCENTS[0];
}

/** Writes --pm-accent / --pm-nav-icon / tinted active fill onto :root. */
export function applyAccent(id: string | null | undefined) {
  const accent = resolveAccent(id);
  const root = document.documentElement;
  root.dataset.accent = accent.id;
  const scheme = root.getAttribute('data-mantine-color-scheme');
  const color = scheme === 'light' ? accent.light : accent.dark;
  root.style.setProperty('--pm-accent', color);
  root.style.setProperty('--pm-nav-icon', color);
  root.style.setProperty('--pm-nav-active', `color-mix(in srgb, ${color} 18%, transparent)`);
  root.style.setProperty('--pm-on-accent', '#ffffff');
}
