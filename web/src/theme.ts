import { Button, createTheme, type MantineColorsTuple } from '@mantine/core';

// Monochrome system. "ink" is the only "color": white in dark mode, near-black in light mode.
const ink: MantineColorsTuple = [
  '#ffffff',
  '#f5f5f7',
  '#e4e4e7',
  '#c8c8cf',
  '#a1a1aa',
  '#6b6b75',
  '#3a3a42',
  '#1f1f24',
  '#141416',
  '#0b0b0f',
];

// Mantine dark scale: [0] text, [2] dimmed, [4] borders, [5] hover, [6] inputs, [7] body.
const dark: MantineColorsTuple = [
  '#f5f5f7',
  '#d4d4d8',
  '#a1a1aa',
  '#6b6b75',
  '#232329',
  '#1a1a1e',
  '#141416',
  '#000000',
  '#000000',
  '#000000',
];

export const theme = createTheme({
  primaryColor: 'ink',
  primaryShade: { light: 9, dark: 0 },
  colors: { ink, dark, red: ink },
  autoContrast: true,
  luminanceThreshold: 0.4,
  black: '#0b0b0f',
  white: '#ffffff',
  fontFamily: "'Inter Variable', Inter, ui-sans-serif, system-ui, -apple-system, 'Segoe UI', Roboto, sans-serif",
  headings: {
    fontFamily: "'Inter Variable', Inter, ui-sans-serif, system-ui, sans-serif",
    fontWeight: '700',
    sizes: {
      h1: { fontSize: '40px', lineHeight: '44px' },
      h2: { fontSize: '24px', lineHeight: '30px' },
      h3: { fontSize: '20px', lineHeight: '26px' },
      h4: { fontSize: '17px', lineHeight: '22px' },
    },
  },
  fontSizes: { xs: '11px', sm: '13px', md: '15px', lg: '17px', xl: '24px' },
  lineHeights: { xs: '1.3', sm: '1.4', md: '1.5', lg: '1.35', xl: '1.25' },
  radius: { xs: '8px', sm: '10px', md: '14px', lg: '20px', xl: '28px' },
  spacing: { xs: '8px', sm: '12px', md: '16px', lg: '24px', xl: '32px' },
  defaultRadius: 'md',
  cursorType: 'pointer',
  focusRing: 'auto',
  components: {
    Button: Button.extend({
      defaultProps: { radius: 'xl', size: 'md' },
      vars: (_theme, props) => {
        const v = props.variant ?? 'filled';
        if (v === 'filled') {
          return { root: { '--button-bg': 'var(--pm-accent)', '--button-hover': 'var(--pm-accent)', '--button-color': 'var(--pm-on-accent)', '--button-bd': 'none' } };
        }
        if (v === 'default' || v === 'light') {
          return { root: { '--button-bg': 'var(--pm-surface)', '--button-hover': 'var(--pm-hover)', '--button-color': 'var(--pm-text)', '--button-bd': 'none' } };
        }
        return { root: {} };
      },
    }),
    ActionIcon: { defaultProps: { variant: 'subtle', color: 'gray', radius: 'xl' } },
    Modal: {
      defaultProps: {
        radius: 'xl',
        centered: true,
        overlayProps: { backgroundOpacity: 0.6, blur: 8 },
        transitionProps: {
          transition: { in: { opacity: 1, transform: 'none' }, out: { opacity: 0, transform: 'translateY(18px) scale(0.95)' }, transitionProperty: 'opacity, transform' },
          duration: 320,
          exitDuration: 180,
          timingFunction: 'cubic-bezier(0.22, 1, 0.36, 1)',
        },
      },
    },
    Drawer: { defaultProps: { overlayProps: { backgroundOpacity: 0.6, blur: 8 } } },
    Tooltip: { defaultProps: { openDelay: 500, color: 'dark' } },
    Menu: { defaultProps: { radius: 'lg', shadow: 'xl', transitionProps: { transition: 'pop-top-right', duration: 220, exitDuration: 120, timingFunction: 'cubic-bezier(0.22, 1, 0.36, 1)' } } },
    Skeleton: { defaultProps: { radius: 'md' } },
    Switch: { defaultProps: { size: 'md' } },
    Chip: { defaultProps: { radius: 'xl' } },
  },
});
