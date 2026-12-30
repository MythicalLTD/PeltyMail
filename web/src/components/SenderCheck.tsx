import { Group, Popover, Stack, Text } from '@mantine/core';
import { IconAlertTriangle, IconCheck, IconLock, IconLockOpen, IconMinus, IconShieldCheck, IconShieldQuestion, IconShieldX, IconX } from '@tabler/icons-react';
import type { Detail, SenderCheck as Check } from '../lib/api';

type Tone = 'good' | 'plain' | 'bad' | 'none';

const FAILED = /^(fail|softfail|hardfail|permerror)$/;
const tone = (c: Check['dkim'], reliable: boolean): Tone =>
  !c || /^(none|neutral|temperror|policy|skipped)$/.test(c.result) ? 'none' : FAILED.test(c.result) ? 'bad' : /pass$/.test(c.result) ? (reliable ? 'good' : 'plain') : 'none';

const WORDS: Record<string, string> = { fail: 'Failed', softfail: 'Failed', hardfail: 'Failed', permerror: 'Failed', temperror: 'Could not be checked', neutral: 'No answer' };
const word = (c: Check['dkim']) => (!c || c.result === 'none' ? 'Missing' : /pass$/.test(c.result) ? 'Passed' : (WORDS[c.result] ?? 'No answer'));

function Chip({ tone: t, label, said }: { tone: Tone; label: string; said: string }) {
  const Icon = t === 'bad' ? IconX : t === 'none' ? IconMinus : IconCheck;
  return (
    <span className="pm-check" data-tone={t} title={`${label}: ${said}`}>
      <Icon size={12} stroke={2.4} aria-hidden />
      {label}
      <span className="pm-sr-only">: {said}</span>
    </span>
  );
}

function Line({ name, what, c }: { name: string; what: string; c?: Check['dkim'] }) {
  return (
    <div>
      <Text fz={13} fw={600}>{name}: {word(c)}</Text>
      <Text fz={12} c="dimmed" style={{ overflowWrap: 'anywhere' }}>{what}{c?.domain ? ` Checked for ${c.domain}.` : ''}</Text>
    </div>
  );
}

/** What the receiving server found out about the sender. A click explains it. */
export function SenderBadges({ m }: { m: Detail }) {
  const c = m.sender_check;
  const domain = m.from?.address.split('@').pop();
  if (!c) {
    return <div className="pm-checks"><Chip tone="none" label="Sender not checked" said="Your mail server did not say whether it checked the sender" /></div>;
  }
  const good = c.verdict === 'verified';
  const Shield = good ? IconShieldCheck : c.verdict === 'failed' ? IconShieldX : IconShieldQuestion;
  const main: Tone = good ? (c.reliable ? 'good' : 'plain') : c.verdict === 'failed' ? 'bad' : 'none';
  return (
    <Popover width={330} position="bottom-start" shadow="md">
      <Popover.Target>
        <button type="button" className="pm-checks">
          <span className="pm-check" data-tone={main}>
            <Shield size={13} stroke={2} aria-hidden />
            {good ? 'Verified sender' : c.verdict === 'failed' ? 'Check failed' : 'Not verified'}
          </span>
          <Chip tone={tone(c.dkim, c.reliable)} label="DKIM" said={word(c.dkim)} />
          <Chip tone={tone(c.spf, c.reliable)} label="SPF" said={word(c.spf)} />
          <Chip tone={tone(c.dmarc, c.reliable)} label="DMARC" said={word(c.dmarc)} />
          {c.tls !== undefined && (
            <span className="pm-check" data-tone={c.tls ? 'plain' : 'none'} title={c.tls ? 'Encrypted on the way' : 'No sign of encryption on the way'}>
              {c.tls ? <IconLock size={12} stroke={2.2} aria-hidden /> : <IconLockOpen size={12} stroke={2.2} aria-hidden />}
              {c.tls ? 'TLS' : 'No TLS'}
            </span>
          )}
        </button>
      </Popover.Target>
      <Popover.Dropdown>
        <Stack gap={10}>
          <Text fz={13}>
            {good
              ? `${c.reliable ? 'This was really' : `According to ${c.by}, this was`} sent by ${domain}. It does not say whether ${domain} can be trusted.`
              : c.verdict === 'failed'
                ? `This says it is from ${domain}, but the check failed.`
                : `Nothing proves that this is from ${domain}.`}
          </Text>
          <Line name="DKIM" what="A signature that shows who sent the mail." c={c.dkim} />
          <Line name="SPF" what="Whether the sending server may send for its domain." c={c.spf} />
          <Line name="DMARC" what="Whether one of these belongs to the address you see." c={c.dmarc} />
          {c.tls !== undefined && (
            <Text fz={12} c="dimmed">{c.tls ? 'It was encrypted on its way to your mail server.' : 'There is no sign that it was encrypted on its way to your mail server.'}</Text>
          )}
          <Text fz={12} c="dimmed" style={{ overflowWrap: 'anywhere' }}>
            Checked by {c.by}.{c.reliable ? '' : ' A sender can write such results into a mail too. They only count if this server removes those.'}
          </Text>
        </Stack>
      </Popover.Dropdown>
    </Popover>
  );
}

/** Something about the sender does not add up: said before the mail itself. */
export function SenderWarning({ m }: { m: Detail }) {
  const address = m.from?.address.toLowerCase() ?? '';
  const domain = address.split('@').pop();
  // "help@bank.test" <someone@else.test>
  const shown = /[\w.+-]+@([\w-]+(?:\.[\w-]+)+)/.exec(m.from?.name ?? '');
  const other = shown && shown[0].toLowerCase() !== address && !`.${domain}`.endsWith(`.${shown[1]!.toLowerCase()}`) ? shown[0] : null;
  const text = [
    other && `The name says ${other}, but this was sent from ${address}.`,
    m.sender_check?.verdict === 'failed' &&
      `This may not be from ${domain}. The sender check failed. Be careful with links and attachments. Mailing lists and forwarded mail can cause this too.`,
  ]
    .filter(Boolean)
    .join(' ');
  if (!text) return null;
  return (
    <Group wrap="nowrap" gap={10} className="pm-reader-banner" data-warn role="alert">
      <IconAlertTriangle size={18} stroke={1.6} color="#ff9f0a" style={{ flexShrink: 0 }} />
      <Text fz={13} style={{ overflowWrap: 'anywhere' }}>{text}</Text>
    </Group>
  );
}
