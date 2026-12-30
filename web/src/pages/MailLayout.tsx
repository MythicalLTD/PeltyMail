import { useEffect, useMemo, useState } from 'react';
import { Box, Group, Stack, Text } from '@mantine/core';
import { useHotkeys } from '@mantine/hooks';
import { IconChecks, IconChevronDown, IconRefresh } from '@tabler/icons-react';
import { Navigate, useLocation, useNavigate, useParams, useSearchParams } from 'react-router';
import type { Folder } from '../lib/api';
import { encodeFolder } from '../lib/format';
import { clearBadge } from '../lib/push';
import { parseMailto } from '../lib/mailto';
import { UNIFIED, useAccounts, useFolders, useIdentities } from '../hooks/data';
import { useCompose } from '../components/Compose';
import { AccountSwitcher, FolderSheet, folderLabel, OfflineBanner, PromoCard, Sidebar, TabBar, TopBar, rememberAccount, useIsDesktop } from '../components/Shell';
import { Circle } from '../components/ui';
import { MessageList, SearchField } from './MessageList';
import { EmptyReader, Reader } from './Reader';

export function MailLayout() {
  const params = useParams();
  const navigate = useNavigate();
  const location = useLocation();
  const [search] = useSearchParams();
  const compose = useCompose();
  const desktop = useIsDesktop();
  const { data: accounts, isLoading } = useAccounts();
  const { data: identities } = useIdentities();
  const [folderSheet, setFolderSheet] = useState(false);

  const unified = params.accountId === 'all';
  const accountId = unified ? UNIFIED : Number(params.accountId);
  const folder = params.folder ? decodeURIComponent(params.folder) : 'INBOX';
  // in the unified inbox the uid param is "<account>-<uid>"
  const [readerAccount, uid] = (() => {
    if (!params.uid) return [accountId, undefined] as const;
    if (unified) {
      const [a, u] = params.uid.split('-').map(Number);
      return [a, u] as const;
    }
    return [accountId, Number(params.uid)] as const;
  })();
  const { data: folders = [] } = useFolders(readerAccount > 0 ? readerAccount : undefined);
  const folderInfo: Folder | undefined = useMemo(() => folders.find((f) => f.path === folder), [folders, folder]);
  const account = accounts?.find((a) => a.id === accountId);
  const searching = search.get('s') === '1' || !!search.get('q');
  const toFilter = search.get('to');
  const toIdentity = identities?.find((i) => i.email === toFilter);

  useEffect(() => {
    if (accountId > 0) rememberAccount(accountId);
  }, [accountId]);
  useEffect(() => clearBadge(), [location.pathname]);

  useHotkeys([
    ['c', () => compose({ mode: 'new', accountId })],
    ['Escape', () => uid && navigate(`/mail/${unified ? 'all' : accountId}/${encodeFolder(folder)}${location.search}`)],
  ]);

  useEffect(() => {
    const mailto = search.get('mailto');
    if (mailto) {
      const { to, cc, bcc, subject, body } = parseMailto(mailto);
      compose({ mode: 'new', accountId, to, cc, bcc, subject, bodyText: body });
    } else if (search.get('compose') === '1') compose({ mode: 'new', accountId });
    if (search.get('share') === '1') {
      void (async () => {
        const { takePendingShare, shareToCompose } = await import('../lib/shareTarget');
        const pending = await takePendingShare();
        if (!pending) {
          compose({ mode: 'new', accountId });
          return;
        }
        const { subject, bodyText } = shareToCompose(pending);
        compose({
          mode: 'new',
          accountId,
          subject,
          bodyText,
          attachments: pending.files,
        });
      })();
    }
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  if (!isLoading && accounts && accounts.length === 0) return <Navigate to="/welcome" replace />;
  if (!isLoading && accounts && !account && !unified) return <Navigate to={`/mail/${accounts[0].id}/INBOX`} replace />;

  const title = unified ? 'All inboxes' : toIdentity ? toIdentity.email : toFilter || (folderInfo ? folderLabel(folderInfo) : folder === 'INBOX' ? 'Inbox' : folder);
  const backToList = () => navigate(`/mail/${unified ? 'all' : accountId}/${encodeFolder(folder)}${location.search}`);

  // the total is missing where the server only looked at part of the mail
  const subtitle = (total: number | undefined, loading: boolean, unread: number) =>
    loading
      ? 'Loading…'
      : total === undefined
        ? unread
          ? `${unread.toLocaleString()} unread`
          : 'Nothing unread'
        : `${total.toLocaleString()} message${total === 1 ? '' : 's'}${unread ? ` · ${unread.toLocaleString()} unread` : ''}`;

  // ---------------------------------------------------------------- desktop
  if (desktop) {
    return (
      <div className="pm-mail-shell">
        <Sidebar />
        <div className="pm-mail-main">
          <OfflineBanner />
          <div className="pm-mail-split" data-reader={uid ? 'open' : 'closed'}>
            <section className="pm-mail-pane pm-mail-pane-list">
              <MessageList
                accountId={accountId}
                folder={folder}
                folderInfo={folderInfo}
                selectedUid={unified ? undefined : uid}
                header={({ total, unread, loading, refresh, refreshing, markAllRead }) => (
                  <Stack gap={10} className="pm-list-head">
                    <Group justify="space-between" align="center" wrap="nowrap" gap={8}>
                      <div style={{ minWidth: 0, flex: 1 }}>
                        <Text className="pm-mail-title" truncate>
                          {title}
                        </Text>
                        <Text fz={13} c="dimmed" className="pm-num" mt={2}>
                          {refreshing ? 'Checking for new mail…' : subtitle(total, loading, unread)}
                        </Text>
                      </div>
                      {markAllRead && (
                        <Circle size={36} label="Mark all as read" onClick={markAllRead}>
                          <IconChecks size={18} stroke={1.75} />
                        </Circle>
                      )}
                      <Circle size={36} label="Check for new mail" onClick={refresh}>
                        <IconRefresh size={18} stroke={1.75} className={refreshing ? 'pm-spin' : undefined} />
                      </Circle>
                    </Group>
                    <div className="pm-mail-search">
                      <SearchField />
                    </div>
                  </Stack>
                )}
              />
            </section>
            <section className="pm-mail-pane pm-mail-pane-reader" aria-hidden={!uid || undefined}>
              {uid ? (
                <Reader key={`${readerAccount}-${folder}-${uid}`} accountId={readerAccount} folder={folder} uid={uid} folders={folders} mobile={false} onBack={backToList} onGone={backToList} />
              ) : (
                <EmptyReader />
              )}
            </section>
          </div>
        </div>
      </div>
    );
  }

  // ----------------------------------------------------------------- mobile
  if (uid) {
    return (
      <Box h="100dvh" style={{ display: 'flex', flexDirection: 'column' }}>
        <OfflineBanner />
        <Box style={{ flex: 1, minHeight: 0 }}>
          <Reader key={`${readerAccount}-${folder}-${uid}`} accountId={readerAccount} folder={folder} uid={uid} folders={folders} mobile onBack={backToList} onGone={backToList} />
        </Box>
      </Box>
    );
  }

  const label = searching ? (search.get('q') ? `Results for “${search.get('q')}”` : 'Search') : title;
  return (
    <>
      <div className="pm-phone-mail">
        <OfflineBanner />
        <TopBar onFolders={() => setFolderSheet(true)} searchMode={search.get('s') === '1'} />
        <MessageList
          accountId={accountId}
          folder={folder}
          folderInfo={folderInfo}
          sections
          header={({ total, unread, loading, refresh, refreshing, markAllRead }) => (
            <Stack gap={14} pt={4}>
              {!searching && <AccountSwitcher />}
              {!searching && <PromoCard />}
              <Group justify="space-between" align="flex-end" wrap="nowrap" px={8}>
                <div style={{ minWidth: 0, flex: 1 }}>
                  <button type="button" className="pm-phone-title" onClick={() => setFolderSheet(true)} aria-label={`${label}. Choose mailbox`} disabled={searching}>
                    <span>{searching ? label : search.get('unread') === '1' ? 'Unread' : search.get('flagged') === '1' ? 'Starred' : label}</span>
                    {!searching && <IconChevronDown size={20} stroke={2.2} aria-hidden />}
                  </button>
                  <Text fz={13} c="dimmed" className="pm-num">
                    {refreshing
                      ? 'Checking for new mail…'
                      : searching || (search.get('unread') && total !== undefined) || search.get('flagged') || search.get('to')
                        ? loading
                          ? 'Loading…'
                          : `${(total ?? 0).toLocaleString()} message${total === 1 ? '' : 's'}`
                        : subtitle(total, loading, unread)}
                  </Text>
                </div>
                {markAllRead && (
                  <Circle label="Mark all as read" onClick={markAllRead}>
                    <IconChecks size={18} stroke={1.75} />
                  </Circle>
                )}
                <Circle label="Check for new mail" onClick={refresh}>
                  <IconRefresh size={18} stroke={1.75} className={refreshing ? 'pm-spin' : undefined} />
                </Circle>
              </Group>
            </Stack>
          )}
        />
      </div>
      <TabBar />
      <FolderSheet opened={folderSheet} onClose={() => setFolderSheet(false)} />
    </>
  );
}
