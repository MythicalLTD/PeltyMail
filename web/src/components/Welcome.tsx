import { useState, type CSSProperties } from 'react';
import { Button, Text, Title, useComputedColorScheme } from '@mantine/core';
import { IconAddressBook, IconCalendar, IconChecklist, IconMail } from '@tabler/icons-react';
import { useBrand } from '../lib/brand';

/** Where each part lands around the logo, in px from its middle. */
const PARTS = [
  { label: 'Mail', icon: IconMail, x: -118, y: -52, turn: -8 },
  { label: 'Calendar', icon: IconCalendar, x: 112, y: -72, turn: 7 },
  { label: 'Contacts', icon: IconAddressBook, x: -102, y: 70, turn: 6 },
  { label: 'Tasks', icon: IconChecklist, x: 122, y: 52, turn: -6 },
];

/** The first thing a new person sees. The logo drops in and its parts come out of it. */
export function Welcome({ name, onStart, onServer }: { name?: string; onStart: () => void; onServer?: () => void }) {
  const brand = useBrand();
  const dark = useComputedColorScheme('dark') === 'dark';
  const [leaving, setLeaving] = useState(false);
  const custom = dark ? brand.hasCustomLogoDark : brand.hasCustomLogoLight;
  const logo = custom ? (dark ? brand.logoDark : brand.logoLight) : '/brand/pelty-logo.png';

  const start = () => {
    if (leaving) return;
    if (window.matchMedia('(prefers-reduced-motion: reduce)').matches) return onStart();
    setLeaving(true);
    setTimeout(onStart, 260);
  };

  return (
    <main className="pm-auth pm-welcome" data-leaving={leaving || undefined}>
      <div className="pm-welcome-stage" aria-hidden>
        {PARTS.map(({ label, icon: Icon, x, y, turn }, i) => (
          <div
            key={label}
            className="pm-welcome-part"
            style={{ '--x': `${x}px`, '--y': `${y}px`, '--turn': `${turn}deg`, '--i': i } as CSSProperties}
          >
            <span>
              <Icon size={26} stroke={1.7} />
            </span>
          </div>
        ))}
        <img className="pm-welcome-logo" src={logo} alt="" draggable={false} />
      </div>
      <div className="pm-welcome-text">
        <Title order={1} fz={{ base: 32, sm: 40 }} lh={1.12} style={{ letterSpacing: '-0.035em', textWrap: 'balance' }}>
          {name ? `Hi ${name}, welcome to ${brand.name}` : `Welcome to ${brand.name}`}
        </Title>
        <Text fz={16} c="dimmed" mt={12} style={{ textWrap: 'balance' }}>
          Mail, calendar, contacts and tasks from all your accounts, in one place.
        </Text>
      </div>
      <Button className="pm-welcome-go" size="lg" h={56} onClick={start} autoFocus>
        Connect your email
      </Button>
      {onServer && (
        <Button className="pm-welcome-go" variant="subtle" color="gray" size="md" mt={-8} onClick={onServer}>
          I use a PeltyMail server
        </Button>
      )}
    </main>
  );
}
