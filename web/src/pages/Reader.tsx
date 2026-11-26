import { useState } from 'react';
import { Anchor, Box, Button, Group, Loader, Menu, SimpleGrid, Skeleton, Stack, Text, Title, Tooltip, UnstyledButton } from '@mantine/core';
import { notifications } from '@mantine/notifications';
import {
  IconArchive,
  IconArrowBackUp,
  IconArrowBackUpDouble,
  IconArrowForwardUp,
  IconArrowLeft,
  IconBan,
  IconDownload,
  IconFile,
  IconFolderSymlink,
  IconMail,
  IconMailOpened,
  IconPhoto,
  IconShieldLock,
  IconStar,
  IconStarFilled,
  IconTrash,
  IconAlertCircle,
  IconInbox,
  IconClock,
  IconPencil,
} from '@tabler/icons-react';
import { api, type Folder, type Summary } from '../lib/api';
import { addrFull, addrLabel, fullDate, humanSize, listDate } from '../lib/format';
import { useIdentities, useMailAction, useMessage, useThread } from '../hooks/data';
import { SnoozeSheet } from '../components/Snooze';
import { Avatar, Circle, EmptyState, IdentityPill } from '../components/ui';
import { MailFrame } from '../components/MailFrame';
import { InviteCard } from '../components/InviteCard';
import { useCompose, whenLabel } from '../components/Compose';
import { useConfirmDelete } from '../lib/confirmDelete';

export function Reader({
  accountId,
  folder,
  uid,
  folders,
  mobile,
  onBack,
  onGone,
}: {
  accountId: number;
  folder: string;
  uid: number;
  folders: Folder[];
  mobile: boolean;
  onBack: () => void;
  onGone: () => void;
}) {
  const { data: m, isLoading, isError, error } = useMessage(accountId, folder, uid);
  const { data: identities } = useIdentities();
  const action = useMailAction(accountId, folder);
  const compose = useCompose();
  const confirmDelete = useConfirmDelete();
  const [remote, setRemote] = useState(false);
  const [snoozing, setSnoozing] = useState(false);
  const { data: thread = [] } = useThread(accountId, folder, uid);
  const isTrash = folders.find((f) => f.path === folder)?.special === 'trash';
  const isDraft = folders.find((f) => f.path === folder)?.special === 'drafts' || !!m?.draft_id;
  const earlier = thread.filter((t) => t.message_id !== m?.message_id && t.date <= (m?.date ?? 0));

  const snooze = async (until: Date) => {
    setSnoozing(false);
    try {
      await api.post(`/accounts/${accountId}/snooze`, { folder, uids: [uid], until: Math.floor(until.getTime() / 1000) });
      notifications.show({ icon: <IconClock size={16} />, message: `Snoozed until ${whenLabel(until)}` });
      onGone();
    } catch (e) {
      notifications.show({ message: (e as Error).message });
    }
  };

  const run = (a: 'read' | 'unread' | 'flag' | 'unflag' | 'archive' | 'delete' | 'spam' | 'move', to?: string) => {
    const go = () => {
      action.mutate({ uids: [uid], action: a, to });
      if (['archive', 'delete', 'spam', 'move'].includes(a)) onGone();
    };
    if (a === 'delete') confirmDelete({ forever: isTrash, onConfirm: go });
    else go();
  };

  const toolbar = (
    <Group justify="space-between" wrap="nowrap" px={{ base: 16, md: 24 }} py={12} className={mobile ? 'pm-glass' : undefined}
      style={mobile ? { position: 'sticky', top: 0, zIndex: 5, paddingTop: 'calc(12px + var(--pm-safe-top))' } : undefined}>
      <Group gap={8} wrap="nowrap">
        {mobile && (
          <Circle label="Back" onClick={onBack}>
            <IconArrowLeft size={20} stroke={1.75} />
          </Circle>
        )}
        <Circle label="Archive" onClick={() => run('archive')} disabled={!m}>
          <IconArchive size={18} stroke={1.75} />
        </Circle>
        <Circle label={isTrash ? 'Delete forever' : 'Delete'} onClick={() => run('delete')} disabled={!m}>
          <IconTrash size={18} stroke={1.75} />
        </Circle>
        <Circle label="Snooze" onClick={() => setSnoozing(true)} disabled={!m}>
          <IconClock size={18} stroke={1.75} />
        </Circle>
        <Menu position="bottom-start" width={220}>
          <Menu.Target>
            <span>
              <Circle label="Move to" disabled={!m}>
                <IconFolderSymlink size={18} stroke={1.75} />
              </Circle>
            </span>
          </Menu.Target>
          <Menu.Dropdown mah={360} style={{ overflowY: 'auto' }}>
            {m && (
              <Menu.Item
                leftSection={<IconDownload size={16} />}
                component="a"
                href={`/api/accounts/${accountId}/messages/${m.uid}/raw?folder=${encodeURIComponent(folder)}`}
              >
                Download .eml
              </Menu.Item>
            )}
            <Menu.Item leftSection={<IconBan size={16} />} onClick={() => run('spam')}>
              Mark as spam
            </Menu.Item>
            <Menu.Divider />
            <Menu.Label>Move to</Menu.Label>
            {folders
              .filter((f) => f.selectable && f.path !== folder)
              .map((f) => (
                <Menu.Item key={f.path} onClick={() => run('move', f.path)}>
                  {f.name}
                </Menu.Item>
              ))}
          </Menu.Dropdown>
        </Menu>
      </Group>
      <Group gap={8} wrap="nowrap">
        <Circle label={m?.seen ? 'Mark unread' : 'Mark read'} onClick={() => run(m?.seen ? 'unread' : 'read')} disabled={!m}>
          {m?.seen ? <IconMail size={18} stroke={1.75} /> : <IconMailOpened size={18} stroke={1.75} />}
        </Circle>
        <Circle label={m?.flagged ? 'Unstar' : 'Star'} onClick={() => run(m?.flagged ? 'unflag' : 'flag')} disabled={!m}>
          {m?.flagged ? <IconStarFilled size={18} /> : <IconStar size={18} stroke={1.75} />}
        </Circle>
      </Group>
    </Group>
  );

  if (isLoading) {
    return (
      <Box h="100%">
        {toolbar}
        <Stack px={{ base: 16, md: 32 }} pt={16} gap="lg">
          <Skeleton height={28} width="70%" />
          <Group>
            <Skeleton circle height={48} />
            <Stack gap={8} style={{ flex: 1 }}>
              <Skeleton height={12} width="40%" />
              <Skeleton height={10} width="25%" />
            </Stack>
          </Group>
          <Skeleton height={280} radius="lg" />
        </Stack>
      </Box>
    );
  }

  if (isError || !m) {
    return (
      <Box h="100%">
        {toolbar}
        <EmptyState icon={<IconAlertCircle size={28} stroke={1.75} />} title="Couldn't open this message" text={(error as Error)?.message} />
      </Box>
    );
  }

  const replyAllPossible = m.to.length + m.cc.length > 1;
  const files = m.attachments.filter((a) => !a.inline);

  return (
    <Box h="100%" className="pm-scroll" style={{ position: 'relative' }}>
      {toolbar}
      <Stack px={{ base: 16, md: 32 }} pt={8} pb={mobile ? 120 : 32} gap={24} maw={920} mx="auto" className="pm-rise">
        <Title order={2} fz={{ base: 24, md: 28 }} lh={1.2} style={{ letterSpacing: '-0.02em', wordBreak: 'break-word' }}>
          {m.subject || '(no subject)'}
        </Title>

        <Group justify="space-between" wrap="nowrap" align="flex-start" gap="md">
          <Group gap={12} wrap="nowrap" style={{ minWidth: 0 }}>
            <Avatar addr={m.from} size={48} />
            <div style={{ minWidth: 0 }}>
              <Text fw={600} fz={17} truncate>
                {addrLabel(m.from)}
              </Text>
              <Menu position="bottom-start" width={320}>
                <Menu.Target>
                  <Anchor component="button" fz={13} c="dimmed" underline="never" style={{ maxWidth: '100%', textAlign: 'left' }}>
                    <Text span fz={13} truncate style={{ display: 'block' }}>
                      {m.from?.address} · to {m.to.map((t) => t.name || t.address).join(', ') || 'undisclosed'}
                    </Text>
                  </Anchor>
                </Menu.Target>
                <Menu.Dropdown p="md">
                  <Stack gap={6}>
                    <Detail label="From" value={m.from ? addrFull(m.from) : ''} />
                    {m.reply_to.length > 0 && <Detail label="Reply-To" value={m.reply_to.map(addrFull).join(', ')} />}
                    <Detail label="To" value={m.to.map(addrFull).join(', ')} />
                    {m.cc.length > 0 && <Detail label="Cc" value={m.cc.map(addrFull).join(', ')} />}
                    <Detail label="Date" value={fullDate(m.date)} />
                  </Stack>
                </Menu.Dropdown>
              </Menu>
            </div>
          </Group>
          <Tooltip label={fullDate(m.date)}>
            <Text fz={13} c="dimmed" className="pm-num" style={{ flexShrink: 0 }}>
              {listDate(m.date)}
            </Text>
          </Tooltip>
        </Group>

        {m.identity && (
          <Group gap={8}>
            <Text fz={13} c="dimmed">
              Sent to
            </Text>
            <IdentityPill match={m.identity} identities={identities} size="lg" />
          </Group>
        )}

        {m.invite && <InviteCard invite={m.invite} status={m.invite_status} accountId={accountId} folder={folder} uid={m.uid} />}

        {earlier.length > 0 && (
          <Stack gap={8}>
            <Text className="pm-eyebrow">
              {earlier.length} earlier message{earlier.length === 1 ? '' : 's'} in this conversation
            </Text>
            {earlier.map((t) => (
              <ThreadItem key={`${t.folder}-${t.uid}`} accountId={accountId} item={t} />
            ))}
          </Stack>
        )}

        {isDraft && (
          <Button size="lg" leftSection={<IconPencil size={18} />} onClick={() => compose({ mode: 'draft', accountId, folder, message: m })}>
            Continue editing
          </Button>
        )}

        {!mobile && !isDraft && (
          <Group gap={8}>
            <Button leftSection={<IconArrowBackUp size={18} />} onClick={() => compose({ mode: 'reply', accountId, folder, message: m })}>
              Reply
            </Button>
            {replyAllPossible && (
              <Button variant="default" leftSection={<IconArrowBackUpDouble size={18} />} onClick={() => compose({ mode: 'replyAll', accountId, folder, message: m })}>
                Reply all
              </Button>
            )}
            <Button variant="default" leftSection={<IconArrowForwardUp size={18} />} onClick={() => compose({ mode: 'forward', accountId, folder, message: m })}>
              Forward
            </Button>
          </Group>
        )}

        {m.html && m.remote_images > 0 && !remote && (
          <Group justify="space-between" wrap="nowrap" gap="sm" className="pm-card" px={16} py={12}>
            <Group gap={12} wrap="nowrap">
              <IconShieldLock size={20} stroke={1.75} color="var(--pm-text-2)" />
              <Text fz={13} c="dimmed">
                {m.remote_images} remote image{m.remote_images === 1 ? '' : 's'} blocked for privacy
              </Text>
            </Group>
            <button className="pm-chip" onClick={() => setRemote(true)}>
              <IconPhoto size={14} /> Show
            </button>
          </Group>
        )}

        {m.html ? (
          <Box style={{ borderRadius: 20, overflow: 'hidden', boxShadow: 'var(--pm-elev-2)' }}>
            <MailFrame html={m.html} allowRemote={remote} />
          </Box>
        ) : (
          <Box className="pm-card" p={{ base: 16, md: 24 }}>
            <Text className="pm-text-body">{m.text || '(empty message)'}</Text>
          </Box>
        )}

        {files.length > 0 && (
          <Stack gap={8}>
            <Text className="pm-eyebrow">
              {files.length} attachment{files.length === 1 ? '' : 's'}
            </Text>
            <SimpleGrid cols={{ base: 1, xs: 2 }} spacing={8}>
              {files.map((a) => {
                const url = `/api/accounts/${accountId}/messages/${uid}/attachments/${a.index}?folder=${encodeURIComponent(folder)}`;
                const previewable = /^image\/(png|jpe?g|gif|webp)$|^application\/pdf$/.test(a.content_type);
                return (
                  <div key={a.index} className="pm-card pm-press" role="link" tabIndex={0}
                    onClick={() => window.open(previewable ? `${url}&inline=true` : url, '_blank', 'noopener')}
                    onKeyDown={(e) => e.key === 'Enter' && window.open(previewable ? `${url}&inline=true` : url, '_blank', 'noopener')}
                    style={{ display: 'flex', alignItems: 'center', gap: 12, padding: 12, cursor: 'pointer' }}>
                    <span className="pm-icontile" style={{ width: 40, height: 40, borderRadius: 12 }}>
                      {a.content_type.startsWith('image/') ? <IconPhoto size={20} stroke={1.75} /> : <IconFile size={20} stroke={1.75} />}
                    </span>
                    <span style={{ minWidth: 0, flex: 1 }}>
                      <Text fz={15} fw={500} truncate>
                        {a.filename}
                      </Text>
                      <Text fz={13} c="dimmed" className="pm-num">
                        {humanSize(a.size)}
                      </Text>
                    </span>
                    <a href={url} download onClick={(e) => e.stopPropagation()} aria-label={`Download ${a.filename}`} style={{ color: 'var(--pm-text-2)' }}>
                      <IconDownload size={18} stroke={1.75} />
                    </a>
                  </div>
                );
              })}
            </SimpleGrid>
          </Stack>
        )}

        {m.list_unsubscribe && <Unsubscribe header={m.list_unsubscribe} onMail={(to) => compose({ mode: 'new', accountId, to: [to] })} />}
      </Stack>

      <SnoozeSheet opened={snoozing} onClose={() => setSnoozing(false)} onPick={snooze} />
      {mobile && !isDraft && (
        <Group
          className="pm-glass"
          gap={8}
          wrap="nowrap"
          px={16}
          pt={12}
          style={{ position: 'fixed', left: 0, right: 0, bottom: 0, zIndex: 20, paddingBottom: 'calc(12px + var(--pm-safe-bottom))', boxShadow: 'inset 0 1px 0 var(--pm-border)' }}
        >
          <Button fullWidth size="lg" leftSection={<IconArrowBackUp size={20} />} onClick={() => compose({ mode: 'reply', accountId, folder, message: m })}>
            Reply
          </Button>
          {replyAllPossible && (
            <Circle size={52} label="Reply all" onClick={() => compose({ mode: 'replyAll', accountId, folder, message: m })}>
              <IconArrowBackUpDouble size={20} stroke={1.75} />
            </Circle>
          )}
          <Circle size={52} label="Forward" onClick={() => compose({ mode: 'forward', accountId, folder, message: m })}>
            <IconArrowForwardUp size={20} stroke={1.75} />
          </Circle>
        </Group>
      )}
    </Box>
  );
}

function ThreadItem({ accountId, item }: { accountId: number; item: Summary }) {
  const [open, setOpen] = useState(false);
  const { data: d, isLoading } = useMessage(accountId, item.folder || 'INBOX', open ? item.uid : undefined);
  return (
    <Box className="pm-card" style={{ overflow: 'hidden' }}>
      <UnstyledButton onClick={() => setOpen((o) => !o)} w="100%" p={14} className="pm-press">
        <Group gap={12} wrap="nowrap">
          <Avatar addr={item.from} size={32} />
          <div style={{ flex: 1, minWidth: 0 }}>
            <Group justify="space-between" wrap="nowrap">
              <Text fz={15} fw={600} truncate>
                {addrLabel(item.from)}
              </Text>
              <Text fz={13} c="dimmed" className="pm-num" style={{ flexShrink: 0 }}>
                {listDate(item.date)}
              </Text>
            </Group>
            {!open && (
              <Text fz={13} c="dimmed" truncate>
                {item.preview || item.subject}
              </Text>
            )}
          </div>
        </Group>
      </UnstyledButton>
      {open && (
        <Box px={14} pb={14}>
          {isLoading && <Skeleton height={80} />}
          {d && (d.html ? <Box style={{ borderRadius: 14, overflow: 'hidden' }}><MailFrame html={d.html} allowRemote={false} /></Box> : <Text className="pm-text-body">{d.text}</Text>)}
        </Box>
      )}
    </Box>
  );
}

function Detail({ label, value }: { label: string; value: string }) {
  return (
    <Text fz={13} style={{ wordBreak: 'break-word' }}>
      <Text span c="dimmed" fz={13}>
        {label}{' '}
      </Text>
      {value}
    </Text>
  );
}

function Unsubscribe({ header, onMail }: { header: string; onMail: (to: string) => void }) {
  const http = header.match(/<(https?:[^>]+)>/)?.[1];
  const mail = header.match(/<mailto:([^>]+)>/)?.[1];
  if (!http && !mail) return null;
  return (
    <Text fz={13} c="dimmed">
      Mailing list ·{' '}
      {http ? (
        <Anchor href={http} target="_blank" rel="noopener noreferrer" fz={13} c="var(--pm-text)">
          Unsubscribe
        </Anchor>
      ) : (
        <Anchor component="button" fz={13} c="var(--pm-text)" onClick={() => onMail(mail!.split('?')[0])}>
          Unsubscribe by email
        </Anchor>
      )}
    </Text>
  );
}

export function EmptyReader() {
  return (
    <Stack h="100%" justify="center">
      <EmptyState icon={<IconInbox size={28} stroke={1.75} />} title="No message selected" text="Pick a message from the list. Press C to compose, / to search." />
    </Stack>
  );
}

export function FullLoader() {
  return (
    <Stack h="100dvh" align="center" justify="center">
      <Loader color="gray" size="sm" />
    </Stack>
  );
}
