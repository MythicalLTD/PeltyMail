import { saveAsNote } from '../lib/mailNote';
import { useEffect, useMemo, useState } from 'react';
import { useLocation, useNavigate } from 'react-router';
import { Anchor, Box, Drawer, Button, Group, Menu, Select, Skeleton, Stack, Text, Textarea, Title, Tooltip, UnstyledButton } from '@mantine/core';
import { useHotkeys } from '@mantine/hooks';
import { modals } from '@mantine/modals';
import { notifications } from '@mantine/notifications';
import { useQuery, useQueryClient } from '@tanstack/react-query';
import {
  IconArchive,
  IconArrowsMove,
  IconWash,
  IconDots,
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
  IconPrinter,
  IconStar,
  IconStarFilled,
  IconTrash,
  IconAlertCircle,
  IconInbox,
  IconClock,
  IconPencil,
  IconSparkles, IconMessageCircle,
  IconLockOpen,
  IconShieldCheck,
  IconShieldX,
  IconUsers,
  IconVideo,
} from '@tabler/icons-react';
import { api, type Addr, type Folder, type Summary } from '../lib/api';
import { useBrand } from '../lib/brand';
import { addrFull, addrLabel, fullDate, humanSize, listDate } from '../lib/format';
import { useAccounts, useMailAction, useMessage, usePrefs, useThread } from '../hooks/data';
import { SnoozeSheet } from '../components/Snooze';
import { Avatar, Circle, EmptyState } from '../components/ui';
import { MailFrame, isSimpleHtml } from '../components/MailFrame';
import { Chat } from '../components/ai/Chat';
import { Summary as SummaryCard } from '../components/ai/Summary';
import { useAi } from '../lib/ai';
import { Markdown } from '../components/Markdown';
import { SmimeBanner } from '../components/Smime';
import { PrivacyBanner, useProtected } from '../components/Privacy';
import { SenderBadges, SenderWarning } from '../components/SenderCheck';
import { InviteCard } from '../components/InviteCard';
import { useCompose, whenLabel } from '../components/Compose';
import { folderLabel } from '../components/Shell';
import { useConfirmDelete } from '../lib/confirmDelete';
import { printMessage } from '../lib/print';
import {
  decryptAndVerify,
  extractPgpArmor,
  looksClearsigned,
  looksEncrypted,
  looksPgpMimeEncrypted,
  type PgpSigStatus,
  verifyClearsigned,
} from '../lib/pgp';
import { openCleanUp, openMoveSender, useRefreshInbox } from '../components/InboxTabs';
import { extractListUnsubscribe, lookalikeWarning, meetingLinksFromText } from '../lib/suiteExtras';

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
  const { data: m, isLoading, error } = useMessage(accountId, folder, uid);
  const { mail: shown, found } = useProtected(m);
  const { data: prefs } = usePrefs();
  const sender = (a: Addr) => ({ account_id: accountId, address: a.address, name: a.name });
  const action = useMailAction(accountId, folder);
  const compose = useCompose();
  const confirmDelete = useConfirmDelete();
  const { data: accounts = [] } = useAccounts();
  const account = accounts.find((a) => a.id === accountId);
  const canWrite = account?.can_write !== false;
  const canSend = account?.can_send !== false;
  const { data: features } = useQuery({
    queryKey: ['features'],
    queryFn: () => api.get<{ shared_mail?: boolean; pgp?: boolean }>('/features'),
    staleTime: 60_000,
  });
  const [remote, setRemote] = useState(false);
  const [snoozing, setSnoozing] = useState(false);
  const [plain, setPlain] = useState<string | null>(null);
  const [pgpSig, setPgpSig] = useState<PgpSigStatus | null>(null);
  const [pgpBusy, setPgpBusy] = useState(false);
  const [summary, setSummary] = useState<'auto' | 'open' | 'closed'>('auto');
  const [asking, setAsking] = useState(false);
  const [askChat, setAskChat] = useState<number | null>(null);
  useEffect(() => {
    setSummary('auto');
    setAsking(false);
    setAskChat(null);
  }, [accountId, folder, uid]);
  const [mdnBusy, setMdnBusy] = useState(false);
  const [mdnLocal, setMdnLocal] = useState<string | null>(null);
  const qc = useQueryClient();
  const { data: thread = [] } = useThread(accountId, folder, uid);
  const isTrash = folders.find((f) => f.path === folder)?.special === 'trash';
  const isDraft = folders.find((f) => f.path === folder)?.special === 'drafts' || !!m?.draft_id;
  const earlier = thread.filter((t) => t.message_id !== m?.message_id && t.date <= (m?.date ?? 0));
  const pgpMimeEnc = !!(m && looksPgpMimeEncrypted(m.attachments));
  const clearsigned = !!(m?.text && looksClearsigned(m.text));
  const armoredEnc = !!(m?.text && looksEncrypted(m.text));
  const pgpActionable = pgpMimeEnc || clearsigned || armoredEnc;
  const unsubscribeUrl = useMemo(() => extractListUnsubscribe(m?.text || m?.html || ''), [m?.text, m?.html]);
  const lookalikeBanner = useMemo(
    () => lookalikeWarning(m?.from?.address, [m?.identity?.address?.split('@')[1] || ''].filter(Boolean)),
    [m?.from?.address, m?.identity?.address],
  );
  const meetingLinks = useMemo(
    () => meetingLinksFromText(`${m?.text || ''}\n${m?.html || ''}`),
    [m?.text, m?.html],
  );

  // from a notification: "#reply", or "#reply=" with what was typed there
  const { hash, pathname, search } = useLocation();
  const navigate = useNavigate();
  useEffect(() => {
    if (!m || m.uid !== uid || !hash.startsWith('#reply')) return;
    navigate(pathname + search, { replace: true });
    let bodyText: string | undefined;
    try {
      bodyText = decodeURIComponent(hash.slice('#reply='.length)) || undefined;
    } catch {
      /* not ours */
    }
    if (canSend) compose({ mode: 'reply', accountId, folder, message: m, bodyText });
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [m, uid, hash]);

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
  const mdnStatus = mdnLocal ?? m?.mdn_status ?? null;
  const showMdnPrompt =
    !!m?.disposition_notification_to && !mdnStatus && canSend && canWrite && !m.is_read_receipt;

  const lookupSenderKey = async () => {
    const email = m?.from?.address;
    if (!email) return null;
    try {
      const k = await api.get<{ armored: string } | null>(`/pgp/keys/lookup?email=${encodeURIComponent(email)}`);
      return k?.armored ?? null;
    } catch {
      return null;
    }
  };

  const openPgp = async () => {
    if (!m) return;
    setPgpBusy(true);
    try {
      const verifyKey = await lookupSenderKey();
      if (clearsigned) {
        const r = await verifyClearsigned(m.text || '', verifyKey);
        setPlain(r.text);
        setPgpSig(r.signature);
        return;
      }
      let armor = m.text && looksEncrypted(m.text) ? extractPgpArmor(m.text) : null;
      if (!armor && pgpMimeEnc) {
        const part =
          m.attachments.find((a) => /octet-stream/i.test(a.content_type)) ||
          m.attachments.find((a) => /encrypted/i.test(a.filename || ''));
        if (part) {
          const url = `/api/accounts/${accountId}/messages/${uid}/attachments/${part.index}?folder=${encodeURIComponent(folder)}`;
          const res = await fetch(url, { credentials: 'same-origin' });
          if (!res.ok) throw new Error('Could not download encrypted part');
          const blob = await res.text();
          armor = extractPgpArmor(blob) || blob;
        }
      }
      if (!armor) throw new Error('No OpenPGP payload found');
      const r = await decryptAndVerify(armor, verifyKey);
      setPlain(r.text);
      setPgpSig(r.signature);
    } catch (e) {
      notifications.show({ message: (e as Error).message });
    } finally {
      setPgpBusy(false);
    }
  };

  const answerMdn = async (action: 'send' | 'ignore') => {
    setMdnBusy(true);
    try {
      const res = await api.post<{ status: string }>(`/accounts/${accountId}/messages/${uid}/mdn`, {
        folder,
        action,
      });
      setMdnLocal(res.status);
      qc.invalidateQueries({ queryKey: ['message', accountId, folder, uid] });
      notifications.show({
        message: action === 'send' ? 'Read receipt sent' : 'Read receipt ignored',
      });
    } catch (e) {
      notifications.show({ message: (e as Error).message });
    } finally {
      setMdnBusy(false);
    }
  };

  const at = { account_id: accountId, folder, uid };
  const { data: ai } = useAi();
  // what was encrypted stays between the two of them
  const aiOk = !!m && !!ai?.ready && !m.smime?.encrypted && !pgpMimeEnc && !armoredEnc;
  const summarize = () => {
    if (ai && !ai.ready) navigate('/settings/ai');
    else setSummary('open');
  };

  const print = () => shown && printMessage(shown, { allowRemote: remote, text: plain });
  // the browser's own print would put the whole app on paper
  useHotkeys([['mod+P', print]]);

  const moveItems = (
    <>
      {m && (
        <Menu.Item leftSection={<IconPrinter size={16} />} onClick={print}>
          Print…
        </Menu.Item>
      )}
      {m && (
        <Menu.Item
          leftSection={<IconDownload size={16} />}
          component="a"
          href={`/api/accounts/${accountId}/messages/${m.uid}/raw?folder=${encodeURIComponent(folder)}`}
        >
          Download .eml
        </Menu.Item>
      )}
      <Menu.Item disabled={!canWrite} leftSection={<IconBan size={16} />} onClick={() => run('spam')}>
        Mark as spam
      </Menu.Item>
      {m?.from?.address && (
        <>
          {prefs?.inbox_tabs !== false && (
            <Menu.Item leftSection={<IconArrowsMove size={16} />} onClick={() => openMoveSender(sender(m.from!))}>
              Move sender…
            </Menu.Item>
          )}
          <Menu.Item disabled={!canWrite} leftSection={<IconWash size={16} />} onClick={() => openCleanUp([sender(m.from!)])}>
            Clean up this sender…
          </Menu.Item>
        </>
      )}
      <Menu.Divider />
      <Menu.Label>Move to</Menu.Label>
      {folders
        .filter((f) => f.selectable && f.path !== folder)
        .map((f) => (
          <Menu.Item disabled={!canWrite} key={f.path} onClick={() => run('move', f.path)}>
            {folderLabel(f)}
          </Menu.Item>
        ))}
    </>
  );

  const toolbar = mobile ? null : (
    <Group
      justify="space-between"
      wrap="nowrap"
      px={{ base: 12, md: 16 }}
      py={8}
      className="pm-reader-toolbar"
    >
      <Group gap={2} wrap="nowrap">
        <Circle label="Close (Esc)" onClick={onBack} size={40}>
          <IconX size={18} stroke={1.6} />
        </Circle>
        <span className="pm-reader-sep" aria-hidden />
        {!isDraft && canSend && (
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
        <Circle label="Archive" onClick={() => run('archive')} disabled={!m || !canWrite} size={40}>
          <IconArchive size={18} stroke={1.6} />
        </Circle>
        <Circle label={isTrash ? 'Delete forever' : 'Delete'} onClick={() => run('delete')} disabled={!m || !canWrite} size={40}>
          <IconTrash size={18} stroke={1.6} />
        </Circle>
        <Circle label="Snooze" onClick={() => setSnoozing(true)} disabled={!m || !canWrite} size={40}>
          <IconClock size={18} stroke={1.6} />
        </Circle>
        <Menu position="bottom-start" width={220}>
          <Menu.Target>
            <span>
              <Circle label="Move to" disabled={!m || !canWrite} size={40}>
                <IconFolderSymlink size={18} stroke={1.6} />
              </Circle>
            </span>
          </Menu.Target>
          <Menu.Dropdown mah={360} style={{ overflowY: 'auto' }}>
            {moveItems}
          </Menu.Dropdown>
        </Menu>
      </Group>
      <Group gap={2} wrap="nowrap">
        <Circle label={m?.seen ? 'Mark unread' : 'Mark read'} onClick={() => run(m?.seen ? 'unread' : 'read')} disabled={!m || !canWrite} size={40}>
          {m?.seen ? <IconMail size={18} stroke={1.6} /> : <IconMailOpened size={18} stroke={1.6} />}
        </Circle>
        <Circle label={m?.flagged ? 'Unstar' : 'Star'} onClick={() => run(m?.flagged ? 'unflag' : 'flag')} disabled={!m || !canWrite} size={40}>
          {m?.flagged ? <IconStarFilled size={18} /> : <IconStar size={18} stroke={1.6} />}
        </Circle>
        <Circle label="Summarize with AI" disabled={!m || (!!ai?.ready && !aiOk)} size={40} onClick={summarize}>
          <IconSparkles size={18} stroke={1.6} />
        </Circle>
        {aiOk && (
          <Circle label="Ask about this mail" size={40} onClick={() => setAsking(true)}>
            <IconMessageCircle size={18} stroke={1.6} />
          </Circle>
        )}
      </Group>
    </Group>
  );

  const mobileBar = mobile && (
    <nav className="pm-reader-dock" aria-label="Message actions">
      <Button variant="subtle" leftSection={<IconArrowLeft size={18} />} onClick={onBack}>Back</Button>
      {m && !isDraft && canSend && (
        <Button leftSection={<IconArrowBackUp size={18} />} onClick={() => compose({ mode: 'reply', accountId, folder, message: m })}>Reply</Button>
      )}
      {m && (
        <Menu position="top-end" width={240}>
          <Menu.Target><Button variant="subtle" leftSection={<IconDots size={18} />}>More</Button></Menu.Target>
          <Menu.Dropdown className="pm-reader-menu">
            {!isDraft && canSend && replyAllPossible && <Menu.Item onClick={() => compose({ mode: 'replyAll', accountId, folder, message: m })}>Reply all</Menu.Item>}
            {!isDraft && canSend && <Menu.Item onClick={() => compose({ mode: 'forward', accountId, folder, message: m })}>Forward</Menu.Item>}
            <Menu.Item disabled={!canWrite} onClick={() => run('archive')}>Archive</Menu.Item>
            <Menu.Item disabled={!canWrite} onClick={() => run('delete')}>{isTrash ? 'Delete forever' : 'Delete'}</Menu.Item>
            <Menu.Item disabled={!canWrite} onClick={() => setSnoozing(true)}>Snooze</Menu.Item>
            <Menu.Item disabled={!canWrite} onClick={() => run(m.seen ? 'unread' : 'read')}>{m.seen ? 'Mark unread' : 'Mark read'}</Menu.Item>
            <Menu.Item disabled={!canWrite} onClick={() => run(m.flagged ? 'unflag' : 'flag')}>{m.flagged ? 'Unstar' : 'Star'}</Menu.Item>
            <Menu.Item onClick={() => shown && void saveAsNote(shown, (key) => navigate(`/notes/${key}`))}>Save as note</Menu.Item>
            <Menu.Item disabled={!!ai?.ready && !aiOk} onClick={summarize}>Summarize with AI</Menu.Item>
            {aiOk && <Menu.Item onClick={() => setAsking(true)}>Ask about this mail</Menu.Item>}
            {moveItems}
          </Menu.Dropdown>
        </Menu>
      )}
    </nav>
  );

  // Keep showing a sealed/cached body if a later refresh fails (502 etc.).
  if (isLoading && !m) {
    return (
      <Box h="100%" className={mobile ? 'pm-reader-phone' : undefined}>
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
        {mobileBar}
      </Box>
    );
  }

  if (!m) {
    return (
      <Box h="100%" className={mobile ? 'pm-reader-phone' : undefined}>
        {toolbar}
        <EmptyState icon={<IconAlertCircle size={28} stroke={1.75} />} title="Couldn't open this message" text={(error as Error)?.message} />
        {mobileBar}
      </Box>
    );
  }

  const files = m.attachments.filter((a) => !a.inline);
  const incoming = !isDraft && folders.find((f) => f.path === folder)?.special !== 'sent' && m.from?.address.toLowerCase() !== account?.email.toLowerCase();
  const toLine = m.to.map((t) => t.name || t.address).join(', ') || 'undisclosed';

  return (
    <Box h="100%" className={mobile ? 'pm-reader-phone' : 'pm-scroll'} style={{ position: 'relative' }}>
      {toolbar}
      <div className={mobile ? 'pm-reader-body pm-scroll' : 'pm-reader-body'}>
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
          {incoming && <SenderBadges m={m} />}
        </header>

        {incoming && <SenderWarning m={m} />}

        {aiOk && !isDraft && summary !== 'closed' && (
          <SummaryCard at={at} m={m} earlier={earlier.length} asked={summary === 'open'} onClose={() => setSummary('closed')} onAsk={() => setAsking(true)} />
        )}
        {aiOk && (
          <Drawer opened={asking} onClose={() => setAsking(false)} position={mobile ? 'bottom' : 'right'} size={mobile ? '92%' : 460} title="Assistant" className="pm-ai-drawer">
            <Chat chatId={askChat} onChat={setAskChat} mail={at} onLeave={() => setAsking(false)} />
          </Drawer>
        )}

        {m.invite && (
          <div className="pm-reader-block">
            <InviteCard invite={m.invite} status={m.invite_status} accountId={accountId} folder={folder} uid={m.uid} />
          </div>
        )}

        {m.is_read_receipt && (
          <Group justify="space-between" wrap="nowrap" gap="sm" className="pm-reader-banner">
            <Group gap={10} wrap="nowrap">
              <IconMailOpened size={18} stroke={1.6} color="var(--pm-text-3)" />
              <Text fz={13} c="dimmed">
                This is a read receipt
              </Text>
            </Group>
          </Group>
        )}

        {showMdnPrompt && (
          <Group justify="space-between" wrap="nowrap" gap="sm" className="pm-reader-banner">
            <Text fz={13} c="dimmed">
              Sender asked for a read receipt
            </Text>
            <Group gap={8} wrap="nowrap">
              <button type="button" className="pm-reader-details" disabled={mdnBusy} onClick={() => answerMdn('ignore')}>
                Ignore
              </button>
              <Button size="compact-sm" loading={mdnBusy} onClick={() => answerMdn('send')}>
                Send receipt
              </Button>
            </Group>
          </Group>
        )}

        {meetingLinks.length > 0 && (
          <Group gap={8} className="pm-reader-block" wrap="wrap">
            {meetingLinks.map((l) => (
              <Anchor key={l.url} href={l.url} target="_blank" rel="noreferrer" className="pm-meeting-chip">
                <IconVideo size={14} stroke={1.7} />
                {l.label}
              </Anchor>
            ))}
          </Group>
        )}

        {features?.shared_mail ? <TeamPanel accountId={accountId} folder={folder} uid={uid} /> : null}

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

        {found && !plain && <PrivacyBanner found={found} remote={remote} onShow={() => setRemote(true)} />}

        {lookalikeBanner && (
          <Group justify="space-between" wrap="nowrap" gap="sm" className="pm-reader-banner" data-warn>
            <Group gap={10} wrap="nowrap">
              <IconAlertCircle size={18} stroke={1.6} color="#ff9f0a" />
              <Text fz={13}>{lookalikeBanner}</Text>
            </Group>
          </Group>
        )}

        {m.smime && <SmimeBanner info={m.smime} accountId={accountId} folder={folder} uid={uid} />}

        {unsubscribeUrl && (
          <Group justify="space-between" wrap="nowrap" gap="sm" className="pm-reader-banner">
            <Text fz={13} c="dimmed">
              This looks like a mailing list
            </Text>
            <Anchor href={unsubscribeUrl} target="_blank" rel="noreferrer" fz={13}>
              Unsubscribe
            </Anchor>
          </Group>
        )}

        {pgpActionable && (
          <div className="pm-reader-block">
            <Group gap={8} wrap="wrap">
              <Button leftSection={<IconLockOpen size={16} />} variant="default" loading={pgpBusy} onClick={openPgp}>
                {clearsigned && !armoredEnc && !pgpMimeEnc ? 'Verify PGP signature' : 'Decrypt PGP message'}
              </Button>
              {pgpSig === 'valid' && (
                <Text fz={13} c="teal" style={{ display: 'inline-flex', alignItems: 'center', gap: 6 }}>
                  <IconShieldCheck size={16} stroke={1.7} /> Signature verified
                </Text>
              )}
              {pgpSig === 'invalid' && (
                <Text fz={13} c="red" style={{ display: 'inline-flex', alignItems: 'center', gap: 6 }}>
                  <IconShieldX size={16} stroke={1.7} /> Bad signature
                </Text>
              )}
              {pgpSig === 'unsigned' && (
                <Text fz={13} c="dimmed">
                  Decrypted · unsigned
                </Text>
              )}
              {pgpSig === 'unknown' && (
                <Text fz={13} c="dimmed">
                  Signed · no public key on file for sender
                </Text>
              )}
            </Group>
            {plain ? <Markdown source={plain} className="pm-text-body" /> : null}
          </div>
        )}

        {plain ? null : shown?.html ? (
          <div className="pm-reader-frame" data-adapted={isSimpleHtml(shown.html) || undefined}>
            <MailFrame html={shown.html} allowRemote={remote} />
          </div>
        ) : (
          <div className="pm-reader-frame pm-reader-text">
            {shown?.text ? <Markdown source={shown.text} className="pm-text-body" /> : <Text className="pm-text-body">(empty message)</Text>}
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
                    onClick={(e) =>
                      previewable
                        ? window.open(`${url}&inline=true`, '_blank', 'noopener')
                        : e.currentTarget.querySelector<HTMLAnchorElement>('a[download]')?.click()
                    }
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
            <Unsubscribe header={m.list_unsubscribe} oneClick={!!m.list_unsubscribe_post} name={m.from?.name || m.from?.address || 'this list'} mail={{ account_id: accountId, folder, uid: m.uid }} />
          </div>
        )}
      </div>

      <SnoozeSheet opened={snoozing} onClose={() => setSnoozing(false)} onPick={snooze} />
      {mobileBar}
    </Box>
  );
}

function TeamPanel({ accountId, folder, uid }: { accountId: number; folder: string; uid: number }) {
  const qc = useQueryClient();
  const q = `folder=${encodeURIComponent(folder)}`;
  const { data: assignment, refetch: refetchAssign } = useQuery({
    queryKey: ['assignment', accountId, folder, uid],
    queryFn: () =>
      api.get<{ assignee_id: number; status: string; updated_at: number } | null>(
        `/accounts/${accountId}/messages/${uid}/assignment?${q}`,
      ),
  });
  const { data: notes = [], refetch: refetchNotes } = useQuery({
    queryKey: ['notes', accountId, folder, uid],
    queryFn: () =>
      api.get<{ id: number; author_id: number; body: string; created_at: string }[]>(
        `/accounts/${accountId}/messages/${uid}/notes?${q}`,
      ),
  });
  const [note, setNote] = useState('');
  const [busy, setBusy] = useState(false);

  const setStatus = async (status: string) => {
    setBusy(true);
    try {
      await api.put(`/accounts/${accountId}/messages/${uid}/assignment`, {
        folder,
        status,
        assignee_id: assignment?.assignee_id,
      });
      await refetchAssign();
      void qc.invalidateQueries({ queryKey: ['assignment', accountId, folder, uid] });
    } catch (e) {
      notifications.show({ color: 'red', message: (e as Error).message });
    } finally {
      setBusy(false);
    }
  };

  const addNote = async () => {
    const body = note.trim();
    if (!body) return;
    setBusy(true);
    try {
      await api.post(`/accounts/${accountId}/messages/${uid}/notes`, { folder, body });
      setNote('');
      await refetchNotes();
    } catch (e) {
      notifications.show({ color: 'red', message: (e as Error).message });
    } finally {
      setBusy(false);
    }
  };

  return (
    <div className="pm-reader-block pm-team-panel">
      <Group gap={8} mb={8}>
        <IconUsers size={16} stroke={1.7} />
        <Text fz={13} fw={600}>
          Team
        </Text>
      </Group>
      <Select
        size="xs"
        label="Assignment"
        data={[
          { value: 'open', label: 'Open' },
          { value: 'waiting', label: 'Waiting' },
          { value: 'done', label: 'Done' },
        ]}
        value={assignment?.status ?? 'open'}
        disabled={busy}
        allowDeselect={false}
        onChange={(v) => v && void setStatus(v)}
        mb={10}
      />
      <Stack gap={6} mb={10}>
        {notes.map((n) => (
          <Markdown key={n.id} source={n.body} className="pm-team-note pm-md-compact" />
        ))}
        {notes.length === 0 && (
          <Text fz={12} c="dimmed">
            No internal notes yet
          </Text>
        )}
      </Stack>
      <Textarea
        size="xs"
        minRows={2}
        placeholder="Add an internal note…"
        value={note}
        onChange={(e) => setNote(e.currentTarget.value)}
        disabled={busy}
      />
      <Button size="compact-sm" mt={8} loading={busy} onClick={addNote} disabled={!note.trim()}>
        Add note
      </Button>
    </div>
  );
}

function ThreadItem({ accountId, item }: { accountId: number; item: Summary }) {
  const [open, setOpen] = useState(false);
  const { data, isLoading } = useMessage(accountId, item.folder || 'INBOX', open ? item.uid : undefined);
  const { mail: d } = useProtected(data);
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

function Unsubscribe({ header, oneClick, name, mail }: { header: string; oneClick: boolean; name: string; mail: { account_id: number; folder: string; uid: number } }) {
  const [state, setState] = useState<'idle' | 'busy' | 'done'>('idle');
  const refresh = useRefreshInbox();
  const http = header.match(/<\s*(https?:[^>]+)>/i)?.[1].replace(/\s/g, '');
  const byMail = /<\s*mailto:[^>]+>/i.test(header);
  const direct = oneClick && !!http?.startsWith('https:');
  const [page, setPage] = useState(!direct && !byMail ? http : undefined);
  if (!http && !byMail) return null;
  const leave = async () => {
    setState('busy');
    try {
      const r = await api.post<{ done?: string; open?: string }>('/newsletters/unsubscribe', mail);
      setPage(r.open);
      setState(r.open ? 'idle' : 'done');
      refresh();
    } catch (e) {
      setState('idle');
      notifications.show({ color: 'red', title: 'Could not unsubscribe', message: (e as Error).message });
    }
  };
  const ask = () =>
    modals.openConfirmModal({
      title: `Unsubscribe from ${name}?`,
      centered: true,
      children: (
        <Text fz={14} c="dimmed">
          {direct ? 'The server tells the sender to take you off the list.' : 'A mail that asks to take you off the list is sent from your address.'}
        </Text>
      ),
      labels: { confirm: 'Unsubscribe', cancel: 'Cancel' },
      onConfirm: () => void leave(),
    });
  return (
    <Text fz={13} c="dimmed">
      Mailing list ·{' '}
      {state === 'done' ? (
        'Unsubscribed. It can take a few days until the mails stop.'
      ) : page ? (
        <Anchor href={page} target="_blank" rel="noopener noreferrer" fz={13} c="var(--pm-text)">
          {direct || byMail ? "Finish on the sender's page" : 'Unsubscribe'}
        </Anchor>
      ) : (
        <Anchor component="button" fz={13} c="var(--pm-text)" disabled={state === 'busy'} onClick={ask}>
          {state === 'busy' ? 'Unsubscribing…' : 'Unsubscribe'}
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
