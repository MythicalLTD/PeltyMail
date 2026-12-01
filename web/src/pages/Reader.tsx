import { useState } from 'react';
import { Anchor, Box, Button, Group, Menu, Skeleton, Stack, Text, Title, Tooltip, UnstyledButton } from '@mantine/core';
import { notifications } from '@mantine/notifications';
import {
  IconArchive,
  IconX,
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
import { useBrand } from '../lib/brand';
import { addrFull, addrLabel, fullDate, humanSize, listDate } from '../lib/format';
import { useMailAction, useMessage, useThread } from '../hooks/data';
import { SnoozeSheet } from '../components/Snooze';
import { Avatar, Circle, EmptyState } from '../components/ui';
import { MailFrame, isSimpleHtml } from '../components/MailFrame';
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

  const replyAllPossible = !!m && m.to.length + m.cc.length > 1;

  const toolbar = (
    <Group
      justify="space-between"
      wrap="nowrap"
      px={{ base: 12, md: 16 }}
      py={8}
      className={mobile ? 'pm-glass pm-reader-toolbar' : 'pm-reader-toolbar'}
      style={mobile ? { position: 'sticky', top: 0, zIndex: 5, paddingTop: 'calc(8px + var(--pm-safe-top))' } : undefined}
    >
      <Group gap={2} wrap="nowrap">
        {!mobile && (
          <>
            <Circle label="Close (Esc)" onClick={onBack} size={40}>
              <IconX size={18} stroke={1.6} />
            </Circle>
            <span className="pm-reader-sep" aria-hidden />
          </>
        )}
        {mobile && (
          <Circle label="Back" onClick={onBack} size={40}>
            <IconArrowLeft size={18} stroke={1.6} />
          </Circle>
        )}
        {!mobile && !isDraft && (
          <>
            <Circle label="Reply" onClick={() => m && compose({ mode: 'reply', accountId, folder, message: m })} disabled={!m} size={40}>
              <IconArrowBackUp size={18} stroke={1.6} />
            </Circle>
            {replyAllPossible && (
              <Circle label="Reply all" onClick={() => m && compose({ mode: 'replyAll', accountId, folder, message: m })} disabled={!m} size={40}>
                <IconArrowBackUpDouble size={18} stroke={1.6} />
              </Circle>
            )}
            <Circle label="Forward" onClick={() => m && compose({ mode: 'forward', accountId, folder, message: m })} disabled={!m} size={40}>
              <IconArrowForwardUp size={18} stroke={1.6} />
            </Circle>
            <span className="pm-reader-sep" aria-hidden />
          </>
        )}
        <Circle label="Archive" onClick={() => run('archive')} disabled={!m} size={40}>
          <IconArchive size={18} stroke={1.6} />
        </Circle>
        <Circle label={isTrash ? 'Delete forever' : 'Delete'} onClick={() => run('delete')} disabled={!m} size={40}>
          <IconTrash size={18} stroke={1.6} />
        </Circle>
        <Circle label="Snooze" onClick={() => setSnoozing(true)} disabled={!m} size={40}>
          <IconClock size={18} stroke={1.6} />
        </Circle>
        <Menu position="bottom-start" width={220}>
          <Menu.Target>
            <span>
              <Circle label="Move to" disabled={!m} size={40}>
                <IconFolderSymlink size={18} stroke={1.6} />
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
      <Group gap={2} wrap="nowrap">
        <Circle label={m?.seen ? 'Mark unread' : 'Mark read'} onClick={() => run(m?.seen ? 'unread' : 'read')} disabled={!m} size={40}>
          {m?.seen ? <IconMail size={18} stroke={1.6} /> : <IconMailOpened size={18} stroke={1.6} />}
        </Circle>
        <Circle label={m?.flagged ? 'Unstar' : 'Star'} onClick={() => run(m?.flagged ? 'unflag' : 'flag')} disabled={!m} size={40}>
          {m?.flagged ? <IconStarFilled size={18} /> : <IconStar size={18} stroke={1.6} />}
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

  const files = m.attachments.filter((a) => !a.inline);
  const toLine = m.to.map((t) => t.name || t.address).join(', ') || 'undisclosed';

  return (
    <Box h="100%" className="pm-scroll" style={{ position: 'relative' }}>
      {toolbar}
      <div className="pm-reader-body">
        <header className="pm-reader-head">
          <Group justify="space-between" wrap="nowrap" align="flex-start" gap="md">
            <Group gap={12} wrap="nowrap" style={{ minWidth: 0 }}>
              <Avatar addr={m.from} size={40} />
              <div style={{ minWidth: 0 }}>
                <Text fw={650} fz={15} truncate lh={1.25}>
                  {addrLabel(m.from)}
                  {m.from?.address && m.from.name ? (
                    <Text span fz={12.5} fw={400} c="dimmed" ml={6}>
                      {m.from.address}
                    </Text>
                  ) : null}
                </Text>
                <Text fz={12} c="dimmed" truncate lh={1.35} mt={2}>
                  To: {toLine}
                  {m.identity && !m.to.some((t) => t.address.toLowerCase() === m.identity!.address.toLowerCase()) ? ` · via ${m.identity.address}` : ''}
                </Text>
              </div>
            </Group>
            <Group gap={10} wrap="nowrap" style={{ flexShrink: 0 }} align="center">
              <Tooltip label={fullDate(m.date)}>
                <Text fz={12} c="dimmed" className="pm-num">
                  {listDate(m.date)}
                </Text>
              </Tooltip>
              <Menu position="bottom-end" width={320}>
                <Menu.Target>
                  <UnstyledButton className="pm-reader-details">Details</UnstyledButton>
                </Menu.Target>
                <Menu.Dropdown p="md">
                  <Stack gap={6}>
                    <Detail label="From" value={m.from ? addrFull(m.from) : ''} />
                    {m.reply_to.length > 0 && <Detail label="Reply-To" value={m.reply_to.map(addrFull).join(', ')} />}
                    <Detail label="To" value={m.to.map(addrFull).join(', ')} />
                    {m.cc.length > 0 && <Detail label="Cc" value={m.cc.map(addrFull).join(', ')} />}
                    {m.identity && <Detail label="Mailbox" value={m.identity.address} />}
                    <Detail label="Date" value={fullDate(m.date)} />
                  </Stack>
                </Menu.Dropdown>
              </Menu>
            </Group>
          </Group>

          <Title order={2} className="pm-reader-subject">
            {m.subject || '(no subject)'}
          </Title>
        </header>

        {m.invite && (
          <div className="pm-reader-block">
            <InviteCard invite={m.invite} status={m.invite_status} accountId={accountId} folder={folder} uid={m.uid} />
          </div>
        )}

        {earlier.length > 0 && (
          <div className="pm-reader-thread">
            <div className="pm-reader-thread-label">{earlier.length} earlier</div>
            {earlier.map((t) => (
              <ThreadItem key={`${t.folder}-${t.uid}`} accountId={accountId} item={t} />
            ))}
          </div>
        )}

        {isDraft && (
          <div className="pm-reader-block">
            <Button size="md" leftSection={<IconPencil size={16} />} onClick={() => compose({ mode: 'draft', accountId, folder, message: m })}>
              Continue editing
            </Button>
          </div>
        )}

        {m.html && m.remote_images > 0 && !remote && (
          <Group justify="space-between" wrap="nowrap" gap="sm" className="pm-reader-banner">
            <Group gap={10} wrap="nowrap">
              <IconShieldLock size={18} stroke={1.6} color="var(--pm-text-3)" />
              <Text fz={13} c="dimmed">
                {m.remote_images} remote image{m.remote_images === 1 ? '' : 's'} blocked
              </Text>
            </Group>
            <button type="button" className="pm-reader-details" onClick={() => setRemote(true)}>
              Show
            </button>
          </Group>
        )}

        {m.html ? (
          <div className="pm-reader-frame" data-adapted={isSimpleHtml(m.html) || undefined}>
            <MailFrame html={m.html} allowRemote={remote} />
          </div>
        ) : (
          <div className="pm-reader-frame pm-reader-text">
            <Text className="pm-text-body">{m.text || '(empty message)'}</Text>
          </div>
        )}

        {files.length > 0 && (
          <div className="pm-reader-files">
            <Text fz={12} fw={600} c="dimmed" mb={6}>
              {files.length} attachment{files.length === 1 ? '' : 's'}
            </Text>
            <Stack gap={4}>
              {files.map((a) => {
                const url = `/api/accounts/${accountId}/messages/${uid}/attachments/${a.index}?folder=${encodeURIComponent(folder)}`;
                const previewable = /^image\/(png|jpe?g|gif|webp)$|^application\/pdf$/.test(a.content_type);
                return (
                  <button
                    key={a.index}
                    type="button"
                    className="pm-reader-file"
                    onClick={() => window.open(previewable ? `${url}&inline=true` : url, '_blank', 'noopener')}
                  >
                    {a.content_type.startsWith('image/') ? <IconPhoto size={16} stroke={1.6} /> : <IconFile size={16} stroke={1.6} />}
                    <span className="pm-reader-file-name">{a.filename}</span>
                    <span className="pm-num pm-reader-file-size">{humanSize(a.size)}</span>
                    <a href={url} download onClick={(e) => e.stopPropagation()} aria-label={`Download ${a.filename}`} className="pm-reader-file-dl">
                      <IconDownload size={16} stroke={1.6} />
                    </a>
                  </button>
                );
              })}
            </Stack>
          </div>
        )}

        {m.list_unsubscribe && (
          <div className="pm-reader-block">
            <Unsubscribe header={m.list_unsubscribe} onMail={(to) => compose({ mode: 'new', accountId, to: [to] })} />
          </div>
        )}
      </div>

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
    <div className="pm-reader-thread-item" data-open={open || undefined}>
      <UnstyledButton onClick={() => setOpen((o) => !o)} className="pm-reader-thread-row">
        <Avatar addr={item.from} size={28} />
        <div style={{ flex: 1, minWidth: 0 }}>
          <Group justify="space-between" wrap="nowrap" gap={8}>
            <Text fz={13} fw={600} truncate>
              {addrLabel(item.from)}
            </Text>
            <Text fz={12} c="dimmed" className="pm-num" style={{ flexShrink: 0 }}>
              {listDate(item.date)}
            </Text>
          </Group>
          {!open && (
            <Text fz={12} c="dimmed" truncate>
              {item.preview || item.subject}
            </Text>
          )}
        </div>
      </UnstyledButton>
      {open && (
        <div className="pm-reader-thread-body">
          {isLoading && <Skeleton height={64} />}
          {d &&
            (d.html ? (
              <div className="pm-reader-frame pm-reader-frame-nested" data-adapted={isSimpleHtml(d.html) || undefined}>
                <MailFrame html={d.html} allowRemote={false} />
              </div>
            ) : (
              <Text className="pm-text-body" fz={14}>
                {d.text}
              </Text>
            ))}
        </div>
      )}
    </div>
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
      <EmptyState icon={<IconInbox size={26} stroke={1.5} />} title="No Message Selected" text="Choose one from the list, or press C to write." />
    </Stack>
  );
}

/** Full-screen branded boot while the session / first mailbox paints. */
export function FullLoader({ label = 'Opening your inbox' }: { label?: string } = {}) {
  const brand = useBrand();
  return (
    <div className="pm-boot pm-boot-live" role="status" aria-live="polite" aria-label={label}>
      <div className="pm-boot-mark">
        <img src={brand.icon} alt="" width={72} height={72} />
      </div>
      <div className="pm-boot-word">{brand.name}</div>
      <div className="pm-boot-bar" aria-hidden="true">
        <i />
      </div>
      <span className="pm-boot-hint">{label}</span>
    </div>
  );
}
