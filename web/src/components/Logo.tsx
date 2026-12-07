import { Text, useComputedColorScheme } from '@mantine/core';
import { useBrand } from '../lib/brand';

export function Logo({ size = 28, withText = true }: { size?: number; withText?: boolean }) {
  const scheme = useComputedColorScheme('dark');
  const brand = useBrand();
  const src = scheme === 'dark' ? brand.logoDark : brand.logoLight;
  return (
    <span style={{ display: 'inline-flex', alignItems: 'center', gap: 10 }}>
      <img src={src} height={size} alt="" style={{ display: 'block', width: 'auto' }} />
      {withText && (
        <Text component="span" fw={700} fz={size * 0.62} lh={1} style={{ letterSpacing: '-0.03em' }}>
          {brand.name}
        </Text>
      )}
    </span>
  );
}
