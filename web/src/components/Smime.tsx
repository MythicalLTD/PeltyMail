import { useState } from 'react';
import { Button, FileButton, PasswordInput, Stack, Text } from '@mantine/core';
import { modals } from '@mantine/modals';
import { notifications } from '@mantine/notifications';
import { useQuery, useQueryClient } from '@tanstack/react-query';
import { IconAlertCircle, IconCertificate, IconLock, IconShieldCheck, IconShieldX, IconTrash } from '@tabler/icons-react';
import { api, type SmimeCert, type SmimeInfo } from '../lib/api';
import { Circle, Group as RowGroup, ListRow, Sheet } from './ui';

export const useSmimeCerts = () =>
  useQuery({ queryKey: ['smime-certs'], queryFn: () => api.get<SmimeCert[]>('/smime/certs'), staleTime: 30_000 });

const day = (t: number) => new Date(t * 1000).toLocaleDateString(undefined, { day: 'numeric', month: 'short', year: 'numeric' });

const toBase64 = (f: File) =>
  new Promise<string>((ok, fail) => {
    const r = new FileReader();
    r.onload = () => ok(String(r.result).split(',')[1] ?? '');
    r.onerror = () => fail(r.error);
    r.readAsDataURL(f);
  });

/** Own certificates and those of other people, for Settings → Encryption. */
export function SmimeSettings() {
  const { data: certs = [] } = useSmimeCerts();
  const qc = useQueryClient();
  const [file, setFile] = useState<File | null>(null);
  const [password, setPassword] = useState('');
  const [busy, setBusy] = useState(false);

  const add = async (f: File, pass: string) => {
    setBusy(true);
    try {
      const r = await api.post<{ own: boolean; emails: string[] }>('/smime/certs', { data: await toBase64(f), password: pass });
      setFile(null);
      notifications.show({ message: r.own ? `You can now sign mail from ${r.emails[0]}` : `You can now encrypt mail to ${r.emails[0]}` });
      void qc.invalidateQueries({ queryKey: ['smime-certs'] });
      // messages that could not be opened before
      void qc.invalidateQueries({ queryKey: ['message'] });
    } catch (e) {
      notifications.show({ message: (e as Error).message });
    } finally {
      setBusy(false);
    }
  };

  const pick = (f: File | null) => {
    if (!f) return;
    setPassword('');
    if (/\.(p12|pfx)$/i.test(f.name)) setFile(f);
    else void add(f, '');
  };

  const remove = (c: SmimeCert) => {
    const go = async () => {
      try {
        await api.del(`/smime/certs/${c.id}`);
        void qc.invalidateQueries({ queryKey: ['smime-certs'] });
      } catch (e) {
        notifications.show({ message: (e as Error).message });
      }
    };
    if (!c.own) return void go();
    modals.openConfirmModal({
      title: 'Remove your certificate?',
      children: <Text fz={14}>Mail encrypted for it can no longer be read here. Keep the certificate file, it cannot be downloaded from PeltyMail.</Text>,
      labels: { confirm: 'Remove', cancel: 'Cancel' },
      confirmProps: { color: 'red' },
      onConfirm: go,
    });
  };

  const row = (c: SmimeCert) => (
    <ListRow
      key={c.id}
      icon={<IconCertificate size={18} stroke={1.75} color={c.expired ? 'var(--pm-negative)' : undefined} />}
      title={c.emails[0] ?? c.name}
      subtitle={`${c.expired ? 'Expired' : 'Valid until'} ${day(c.not_after)} · from ${c.issuer}${c.can_encrypt ? '' : ' · only for signing'}`}
      chevron={false}
      right={
        <Circle size={36} label="Remove" onClick={() => remove(c)}>
          <IconTrash size={16} />
        </Circle>
      }
    />
  );
  const own = certs.filter((c) => c.own);
  const others = certs.filter((c) => !c.own);

  return (
    <>
      <RowGroup title="Your S/MIME certificates" footer="A .p12 or .pfx file from your company or a certificate authority. PeltyMail keeps the private key encrypted with your other passwords.">
        {own.map(row)}
        <FileButton onChange={pick} accept=".p12,.pfx,.cer,.crt,.pem,.der">
          {(props) => <ListRow title={busy && !file ? 'Adding…' : 'Import a certificate'} onClick={props.onClick} />}
        </FileButton>
      </RowGroup>
      <RowGroup title="Certificates of other people" footer="Added when you open a message with a trusted signature. You can also import a .cer or .pem file above.">
        {others.map(row)}
        {others.length === 0 && <ListRow title="None yet" chevron={false} />}
      </RowGroup>
      <Sheet opened={!!file} onClose={() => setFile(null)} title="Password of the certificate" size="auto" width={420}>
        <form
          onSubmit={(e) => {
            e.preventDefault();
            if (file) void add(file, password);
          }}
        >
          <Stack>
            <PasswordInput
              label={file?.name}
              description="You chose it, or got it together with the file."
              value={password}
              onChange={(e) => setPassword(e.currentTarget.value)}
              autoComplete="off"
              data-autofocus
            />
            <Button type="submit" size="lg" fullWidth loading={busy}>
              Import
            </Button>
          </Stack>
        </form>
      </Sheet>
    </>
  );
}

/** What we know about the protection of an open message. */
export function SmimeBanner({ info, accountId, folder, uid }: { info: SmimeInfo; accountId: number; folder: string; uid: number }) {
  const qc = useQueryClient();
  const [busy, setBusy] = useState(false);
  const s = info.signature;
  const who = s ? s.email || s.name : '';

  const trust = async () => {
    setBusy(true);
    try {
      await api.post('/smime/trust', { account_id: accountId, folder, uid, fingerprint: s!.fingerprint });
      await qc.invalidateQueries({ queryKey: ['message', accountId, folder, uid] });
      void qc.invalidateQueries({ queryKey: ['smime-certs'] });
    } catch (e) {
      notifications.show({ message: (e as Error).message });
    } finally {
      setBusy(false);
    }
  };
  const askTrust = () =>
    modals.openConfirmModal({
      title: `Trust ${who}?`,
      children: (
        <Stack gap={8}>
          <Text fz={14}>No known authority vouches for this certificate. If it matters, compare the fingerprint with the sender by phone first.</Text>
          <Text fz={12} ff="monospace">
            {s!.fingerprint.match(/.{1,4}/g)!.join(' ')}
          </Text>
        </Stack>
      ),
      labels: { confirm: 'Trust', cancel: 'Cancel' },
      onConfirm: trust,
    });

  const signed = s && {
    valid: `Signed by ${who}, certificate from ${s.issuer}`,
    unknown_issuer: s.expired ? `Signed by ${who} with an expired certificate` : `Signed by ${who}, but the issuer "${s.issuer}" is not known`,
    other_signer: `Signed by ${who}, who is not the sender`,
    changed: 'This message was changed after it was signed',
    unsupported: 'Signed in a way PeltyMail cannot check',
  }[s.verdict];
  const bad = !!info.error || s?.verdict === 'changed' || s?.verdict === 'other_signer';
  const Icon = info.error ? IconAlertCircle : bad ? IconShieldX : s ? (s.verdict === 'valid' ? IconShieldCheck : IconAlertCircle) : IconLock;
  const text = info.error ?? [info.encrypted && 'Encrypted', signed].filter(Boolean).join(' · ');

  return (
    <div className="pm-reader-banner" data-warn={bad || undefined} style={{ display: 'flex', alignItems: 'center', gap: 10 }}>
      <Icon size={18} stroke={1.6} style={{ flexShrink: 0 }} color={bad ? '#ff9f0a' : s?.verdict === 'valid' ? 'var(--mantine-color-teal-6)' : undefined} />
      <Text fz={13} style={{ flex: 1, minWidth: 0, overflowWrap: 'anywhere' }}>
        {text}
      </Text>
      {s?.verdict === 'unknown_issuer' && !s.expired && (
        <Button size="compact-sm" variant="default" loading={busy} onClick={askTrust}>
          Trust
        </Button>
      )}
    </div>
  );
}
