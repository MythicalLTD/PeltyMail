/** Themes for notes, on the screen and on public pages. The colors are in notes.css. */
export const THEMES = [
  { key: 'app', name: 'Like the app', dark: null },
  { key: 'paper', name: 'Paper', dark: false },
  { key: 'ink', name: 'Ink', dark: false },
  { key: 'rose', name: 'Rose', dark: false },
  { key: 'lilac', name: 'Lilac', dark: false },
  { key: 'night', name: 'Night', dark: true },
  { key: 'ocean', name: 'Ocean', dark: true },
  { key: 'forest', name: 'Forest', dark: true },
] as const;
export const FONTS = [
  { value: 'sans', label: 'Modern' },
  { value: 'serif', label: 'Book' },
  { value: 'mono', label: 'Typewriter' },
];
export const WIDTHS = [
  { value: 'normal', label: 'Normal' },
  { value: 'wide', label: 'Wide' },
  { value: 'full', label: 'Full' },
];

export interface Look {
  theme: string;
  font: string;
  width: string;
}

export function parseLook(s: string | undefined): Look {
  const [theme, font, width] = (s ?? '').split('-');
  const known = (list: readonly { value: string }[], v?: string) => (list.some((x) => x.value === v) ? v! : list[0]!.value);
  return { theme: THEMES.some((t) => t.key === theme) ? theme! : 'app', font: known(FONTS, font), width: known(WIDTHS, width) };
}

export const lookText = (l: Look) => `${l.theme}-${l.font}-${l.width}`;
export const lookAttrs = (l: Look) => ({ 'data-theme': l.theme, 'data-font': l.font, 'data-width': l.width });
export const isDark = (l: Look, app: string) => THEMES.find((t) => t.key === l.theme)?.dark ?? app === 'dark';
