import { useEffect, useState, type ReactNode } from 'react';
import { Drawer, Modal, Text } from '@mantine/core';
import { useMediaQuery } from '@mantine/hooks';
import { IconChevronRight } from '@tabler/icons-react';
import type { Addr, Identity, IdentityMatch } from '../lib/api';
import { initials } from '../lib/format';
import { avatarUrl, markMissing, onAvatarsChanged } from '../lib/avatars';

// --------------------------------------------------------- identity pill

export function monogram(identity: Identity | undefined, address: string): string {
  const name = identity?.name?.trim();
  if (name) {
    const parts = name.split(/\s+/).filter(Boolean);
    if (parts.length >= 2) return (parts[0][0] + parts[1][0]).toUpperCase();
    if (parts[0].length >= 2) return parts[0].slice(0, 2).toUpperCase();
  }
  const domain = address.split('@')[1] || address;
  return domain.slice(0, 2).toUpperCase();
}

function Mono({ identity, address }: { identity: Identity | undefined; address: string }) {
  if (identity?.avatar) return <img className="pm-mono pm-mono-img" src={`/api/identities/${identity.id}/avatar?v=${identity.avatar}`} alt="" />;
  return <span className="pm-mono">{monogram(identity, address)}</span>;
}

/** Small round mark for a sender address: its picture if uploaded, else a monogram. */
export function IdentityMark({ identity, address, size = 20 }: { identity: Identity | undefined; address: string; size?: number }) {
  const style = { width: size, height: size, fontSize: Math.round(size * 0.42) };
  if (identity?.avatar) return <img className="pm-mono pm-mono-img" style={style} src={`/api/identities/${identity.id}/avatar?v=${identity.avatar}`} alt="" />;
  return (
    <span className="pm-mono" style={style}>
      {monogram(identity, address)}
    </span>
  );
}

export function IdentityPill({
  match,
  identities,
  size = 'sm',
}: {
  match: IdentityMatch | null | undefined;
  identities: Identity[] | undefined;
  size?: 'sm' | 'lg';
}) {
  if (!match) return null;
  const ident = identities?.find((i) => i.id === match.identity_id);
  const local = match.address.split('@')[0];
  return (
    <span className={`pm-pill ${size === 'lg' ? 'pm-pill-lg' : ''}`} title={match.address}>
      <Mono identity={ident} address={match.address} />
      <span>{size === 'lg' ? match.address : `${local}@`}</span>
    </span>
  );
}

export function AddressPill({ identity }: { identity: Identity }) {
  return (
    <span className="pm-pill pm-pill-lg">
      <Mono identity={identity} address={identity.email.replaceAll('*', 'x')} />
      <span>{identity.email}</span>
    </span>
  );
}

// ---------------------------------------------------------------- avatar

function useAvatarTick() {
  const [, set] = useState(0);
  useEffect(() => {
    const off = onAvatarsChanged(() => set((n) => n + 1));
    return () => {
      off();
    };
  }, []);
}

export function Avatar({ addr, size = 40, selected }: { addr: Addr | null | undefined; size?: number; selected?: boolean }) {
  useAvatarTick();
  const url = addr?.address ? avatarUrl(addr.address) : null;
  const [loaded, setLoaded] = useState<string | null>(null);
  const [failed, setFailed] = useState<string | null>(null);
  const show = url && failed !== url;
  return (
    <span className="pm-avatar" data-selected={selected} data-img={!selected && show && loaded === url ? 'true' : undefined} style={{ width: size, height: size, fontSize: size * 0.33 }}>
      <span className="pm-avatar-text">{selected ? '✓' : initials(addr)}</span>
      {show && !selected && (
        <img
          key={url}
          src={url}
          alt=""
          loading="lazy"
          decoding="async"
          draggable={false}
          onLoad={() => setLoaded(url)}
          onError={() => {
            if (addr?.address) markMissing(addr.address);
            setFailed(url);
          }}
        />
      )}
    </span>
  );
}

export function PersonAvatar({ person, size = 36 }: { person: { id?: number; name: string; email: string; avatar?: number | null }; size?: number }) {
  const [failed, setFailed] = useState<string | null>(null);
  const src = person.id && person.avatar ? `/api/admin/users/${person.id}/avatar?v=${person.avatar}` : null;
  if (!src || src === failed) return <Avatar addr={{ name: person.name, address: person.email }} size={size} />;
  return <span className="pm-avatar" data-img="true" style={{ width: size, height: size }}><img src={src} alt="" loading="lazy" onError={() => setFailed(src)} /></span>;
}

/** Your own picture (or a monogram) */
export function SelfAvatar({ name, version, size = 40, src, plain }: { name?: string; version?: number | null; size?: number; src?: string; plain?: boolean }) {
  return (
    <span className={plain ? 'pm-avatar' : 'pm-avatar pm-avatar-self'} data-img={version ? 'true' : undefined} style={{ width: size, height: size, fontSize: size * 0.36, ...(plain ? { background: 'transparent' } : {}) }}>
      <span className="pm-avatar-text">{(name || '?').slice(0, 1).toUpperCase()}</span>
      {version ? <img src={`${src ?? '/api/me/avatar'}?v=${version}`} alt="" draggable={false} /> : null}
    </span>
  );
}

// ------------------------------------------------------------ list rows

export function Group({ children, title, footer }: { children: ReactNode; title?: string; footer?: ReactNode }) {
  return (
    <div className="pm-settings-group">
      {title && <div className="pm-settings-group-title">{title}</div>}
      <div className="pm-card pm-group">{children}</div>
      {footer && (
        <Text size="sm" c="dimmed" px={4} mt={8}>
          {footer}
        </Text>
      )}
    </div>
  );
}

export function ListRow({
  avatar,
  icon,
  tint,
  title,
  subtitle,
  right,
  onClick,
  chevron = !!onClick,
  danger,
  active,
}: {
  avatar?: ReactNode;
  icon?: ReactNode;
  /** iOS Settings-style colored icon tile */
  tint?: string;
  title: ReactNode;
  subtitle?: ReactNode;
  right?: ReactNode;
  onClick?: () => void;
  chevron?: boolean;
  danger?: boolean;
  active?: boolean;
}) {
  const Comp = onClick ? 'button' : 'div';
  return (
    <Comp className="pm-listrow" onClick={onClick} data-active={active} data-danger={danger || undefined} type={onClick ? 'button' : undefined} style={{ cursor: onClick ? 'pointer' : 'default' }}>
      {avatar}
      {icon && (
        <span className={tint ? 'pm-settings-icon' : 'pm-icontile'} style={tint ? { background: tint } : undefined}>
          {icon}
        </span>
      )}
      <span className="pm-listrow-text">
        <Text className="pm-listrow-title" truncate fw={danger ? 600 : 400}>
          {title}
        </Text>
        {subtitle && (
          <Text className="pm-listrow-sub" truncate>
            {subtitle}
          </Text>
        )}
      </span>
      {right}
      {chevron && <IconChevronRight size={16} stroke={2} color="var(--pm-text-3)" style={{ flexShrink: 0, opacity: 0.55 }} />}
    </Comp>
  );
}

// ------------------------------------------------- sheet (mobile) / modal

export function Sheet({
  opened,
  onClose,
  title,
  children,
  size = 'auto',
  width = 520,
  closeOnClickOutside = true,
  closeOnEscape = true,
  withCloseButton = true,
  className = '',
}: {
  opened: boolean;
  onClose: () => void;
  title?: ReactNode;
  children: ReactNode;
  size?: string;
  width?: number;
  closeOnClickOutside?: boolean;
  closeOnEscape?: boolean;
  withCloseButton?: boolean;
  /** Added to the phone sheet. */
  className?: string;
}) {
  const mobile = useMediaQuery('(max-width: 48em)');
  // Modal/Drawer already wrap title in <h2>; don't nest another heading
  const header = title ? (
    <Text component="span" fz={20} fw={700} style={{ letterSpacing: '-0.02em' }}>
      {title}
    </Text>
  ) : undefined;
  if (mobile) {
    return (
      <Drawer
        opened={opened}
        onClose={onClose}
        position="bottom"
        size={size}
        className={`pm-sheet ${size === 'auto' ? 'pm-sheet-auto' : ''} ${className}`}
        title={header}
        closeOnClickOutside={closeOnClickOutside}
        closeOnEscape={closeOnEscape}
        withCloseButton={withCloseButton}
        transitionProps={{ transition: 'slide-up', duration: 380, exitDuration: 240, timingFunction: 'cubic-bezier(0.22, 1, 0.36, 1)' }}
        styles={{ content: { maxHeight: '92dvh' } }}
      >
        {children}
      </Drawer>
    );
  }
  return (
    <Modal
      opened={opened}
      onClose={onClose}
      title={header}
      size={width}
      closeOnClickOutside={closeOnClickOutside}
      closeOnEscape={closeOnEscape}
      withCloseButton={withCloseButton}
      padding="lg"
    >
      {children}
    </Modal>
  );
}

// ------------------------------------------------------------ states

export function EmptyState({ icon, title, text, action }: { icon: ReactNode; title: string; text?: string; action?: ReactNode }) {
  return (
    <div className="pm-empty pm-rise">
      <span className="pm-empty-icon">{icon}</span>
      <Text className="pm-empty-title">{title}</Text>
      {text && <Text className="pm-empty-text">{text}</Text>}
      {action ? <div className="pm-empty-action">{action}</div> : null}
    </div>
  );
}

export function SuccessCheck({ size = 72 }: { size?: number }) {
  return (
    <svg width={size} height={size} viewBox="0 0 72 72" aria-hidden>
      <circle className="pm-success-circle" cx="36" cy="36" r="36" fill="var(--pm-accent)" style={{ transformOrigin: 'center' }} />
      <path className="pm-success-check" d="M22 37 L32 47 L51 27" fill="none" stroke="var(--pm-on-accent)" strokeWidth="5" strokeLinecap="round" strokeLinejoin="round" />
    </svg>
  );
}

export function Circle({
  children,
  label,
  onClick,
  primary,
  disabled,
  size = 44,
}: {
  children: ReactNode;
  label: string;
  onClick?: () => void;
  primary?: boolean;
  disabled?: boolean;
  size?: number;
}) {
  return (
    <button
      type="button"
      className="pm-circle"
      data-primary={primary}
      onClick={onClick}
      disabled={disabled}
      aria-label={label}
      title={label}
      style={{ width: size, height: size }}
    >
      {children}
    </button>
  );
}

export function Chip({ active, onClick, children }: { active?: boolean; onClick: () => void; children: ReactNode }) {
  return (
    <button type="button" className="pm-chip" data-active={!!active} onClick={onClick} aria-pressed={!!active}>
      {children}
    </button>
  );
}
