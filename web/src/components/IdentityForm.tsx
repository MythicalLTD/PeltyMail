import { useState } from 'react';
import { Button, Group, Select, Stack, Switch, Text, TextInput } from '@mantine/core';
import { useForm } from '@mantine/form';
import { notifications } from '@mantine/notifications';
import { useQueryClient } from '@tanstack/react-query';
import { IconAsterisk, IconInfoCircle } from '@tabler/icons-react';
import { api, type Identity } from '../lib/api';
import { keys, useAccounts } from '../hooks/data';
import { AvatarEditor } from './AvatarEditor';
import { SignatureField } from './RichText';
import { monogram } from './ui';

export function IdentityForm({ identity, onDone }: { identity?: Identity; onDone?: () => void }) {
  const qc = useQueryClient();
  const { data: accounts } = useAccounts();
  const [loading, setLoading] = useState(false);
  const form = useForm({
    initialValues: {
      account_id: String(identity?.account_id ?? accounts?.[0]?.id ?? ''),
      name: identity?.name ?? '',
      email: identity?.email ?? '',
      reply_to: identity?.reply_to ?? '',
      signature: identity?.signature ?? '',
      is_default: identity?.is_default ?? false,
      notify: identity?.notify ?? true,
      can_send: identity?.can_send ?? true,
    },
    validate: {
      account_id: (v) => (v ? null : 'Pick an account'),
      email: (v) => (/^(\*|[^\s@]+)@[^\s@]+\.[^\s@]+$/.test(v.trim()) ? null : 'Use name@domain.com or *@domain.com'),
    },
  });

  const wildcard = form.values.email.trim().startsWith('*@');
  const receiveOnly = !form.values.can_send;

  const submit = form.onSubmit(async (v) => {
    setLoading(true);
    try {
      const body = {
        ...v,
        account_id: Number(v.account_id),
        is_default: v.can_send && v.is_default,
      };
      if (identity) await api.put(`/identities/${identity.id}`, body);
      else await api.post('/identities', body);
      await qc.invalidateQueries({ queryKey: keys.identities });
      await qc.invalidateQueries({ queryKey: ['messages'] });
      notifications.show({ message: identity ? 'Identity updated' : 'Identity added' });
      onDone?.();
    } catch (e) {
      notifications.show({ message: (e as Error).message });
    } finally {
      setLoading(false);
    }
  });

  return (
    <form onSubmit={submit}>
      <Stack>
        {identity && (
          <AvatarEditor
            path={`/identities/${identity.id}/avatar`}
            version={identity.avatar}
            size={64}
            fallback={monogram(identity, identity.email.replaceAll('*', 'x'))}
            onChange={() => qc.invalidateQueries({ queryKey: keys.identities })}
          />
        )}
        <Select
          label="Send through account"
          data={(accounts ?? []).map((a) => ({ value: String(a.id), label: `${a.name} (${a.email})` }))}
          allowDeselect={false}
          {...form.getInputProps('account_id')}
        />
        <TextInput
          label="Address"
          placeholder="support@yourdomain.com  or  *@yourdomain.com"
          autoCapitalize="none"
          leftSection={wildcard ? <IconAsterisk size={14} /> : undefined}
          {...form.getInputProps('email')}
        />
        {wildcard ? (
          <Group gap={12} wrap="nowrap" align="flex-start" className="pm-card" p={16} style={{ background: 'var(--pm-sunken)', boxShadow: 'none' }}>
            <IconInfoCircle size={20} style={{ flexShrink: 0 }} color="var(--pm-text-2)" />
            <Text fz={13} c="dimmed">
              Catch-all: tags mail to <b>any</b> @{form.values.email.trim().slice(2) || 'domain'} address and lets you <b>reply</b> from that exact
              address. New messages still use your main address, not random *@ ones. SMTP must allow sending as these addresses (e.g. Mailcow
              sender ACL).
            </Text>
          </Group>
        ) : null}
        <TextInput label="Sender name" placeholder="e.g. Veyrium Labs Support" {...form.getInputProps('name')} />
        <TextInput label="Reply-To (optional)" placeholder="Leave empty to reply to the sender address" {...form.getInputProps('reply_to')} />
        <SignatureField label="Signature" value={form.values.signature} onChange={(v) => form.setFieldValue('signature', v)} />
        <Switch
          label="Receive only"
          description="Tags inbox mail for this address, but it won’t appear when choosing who to send as."
          checked={receiveOnly}
          onChange={(e) => {
            const on = e.currentTarget.checked;
            form.setFieldValue('can_send', !on);
            if (on) form.setFieldValue('is_default', false);
          }}
        />
        <Switch
          label="Default identity for new messages"
          disabled={receiveOnly}
          {...form.getInputProps('is_default', { type: 'checkbox' })}
        />
        <Switch
          label="Push notifications for mail to this address"
          description={wildcard ? 'Covers every address on the domain. Use a rule to mute single addresses.' : undefined}
          {...form.getInputProps('notify', { type: 'checkbox' })}
        />
        <Button type="submit" size="lg" fullWidth loading={loading}>
          {identity ? 'Save' : 'Add address'}
        </Button>
      </Stack>
    </form>
  );
}
