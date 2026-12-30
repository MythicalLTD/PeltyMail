import { useMemo, useState } from 'react';
import { ActionIcon, Anchor, Box, Button, Checkbox, Group, Loader, Menu, Select, Stack, Text, TextInput, Title } from '@mantine/core';
import { modals } from '@mantine/modals';
import { notifications } from '@mantine/notifications';
import { useQuery } from '@tanstack/react-query';
import { IconAlertCircle, IconArrowsMove, IconDots, IconExternalLink, IconMailOff, IconNews, IconSearch, IconWash } from '@tabler/icons-react';
import { api } from '../lib/api';
import { letterKey, sortLetters, stillSending, type LetterSort, type Newsletter } from '../lib/inbox';
import { listDate } from '../lib/format';
import { useAccounts } from '../hooks/data';
import { AppFrame } from '../components/Shell';
import { Avatar, EmptyState } from '../components/ui';
import { openCleanUp, openMoveSender, useRefreshInbox } from '../components/InboxTabs';

interface Answer {
  senders: Newsletter[];
  /** accounts of which only the newest mail was looked at */
  partial: number[];
  failed: number[];
}
interface Page {
  letter: Newsletter;
  url: string;
}

const label = (n: Newsletter) => n.name || n.address;

/** One line per way, so nobody is surprised by a mail that leaves in their name. */
function whatHappens(list: Newsletter[]): string[] {
  const n = (way: Newsletter['way']) => list.filter((x) => x.way === way).length;
  return [
    n('one_click') > 0 && `${n('one_click')} with one request from the server. If a sender refuses it, a mail is sent instead.`,
    n('mail') > 0 && `${n('mail')} by sending a mail from your address.`,
    n('page') > 0 && `${n('page')} on the sender's page, which you open and finish yourself.`,
  ].filter((x): x is string => !!x);
}

export default function NewslettersPage() {
  const { data: accounts = [] } = useAccounts();
  const { data, isLoading, error, refetch } = useQuery({ queryKey: ['newsletters'], queryFn: () => api.get<Answer>('/newsletters'), staleTime: 5 * 60_000 });
  const refresh = useRefreshInbox();
  const [picked, setPicked] = useState<Set<string>>(new Set());
  const [sort, setSort] = useState<LetterSort>('most');
  const [find, setFind] = useState('');
  const [busy, setBusy] = useState<{ done: number; of: number } | null>(null);
  const [pages, setPages] = useState<Page[]>([]);

  const all = useMemo(() => sortLetters(data?.senders ?? [], sort), [data, sort]);
  const shown = useMemo(() => {
    const q = find.trim().toLowerCase();
    return q ? all.filter((n) => n.address.includes(q) || n.name?.toLowerCase().includes(q)) : all;
  }, [all, find]);
  const chosen = all.filter((n) => picked.has(letterKey(n)));
  const leavable = chosen.filter((n) => n.way);
  const emailOf = (id: number) => accounts.find((a) => a.id === id)?.email ?? '';

  const toggle = (n: Newsletter) =>
    setPicked((s) => {
      const next = new Set(s);
      if (!next.delete(letterKey(n))) next.add(letterKey(n));
      return next;
    });

  const leave = async (list: Newsletter[]) => {
    let left = 0;
    const open: Page[] = [];
    const failed: Newsletter[] = [];
    for (const [i, n] of list.entries()) {
      setBusy({ done: i, of: list.length });
      try {
        const r = await api.post<{ done?: string; open?: string }>('/newsletters/unsubscribe', { account_id: n.account_id, folder: n.folder, uid: n.uid });
        if (r.open) open.push({ letter: n, url: r.open });
        else left++;
      } catch {
        failed.push(n);
      }
    }
    setBusy(null);
    setPages((p) => [...p.filter((x) => !open.some((o) => letterKey(o.letter) === letterKey(x.letter))), ...open]);
    // those that failed stay picked, to try again
    setPicked(new Set(failed.map(letterKey)));
    refresh();
    if (left) notifications.show({ message: `Unsubscribed from ${left === 1 && list.length === 1 ? label(list[0]) : left}. It can take a few days until the mails stop.` });
    if (failed.length) notifications.show({ color: 'red', title: 'Could not unsubscribe', message: failed.map(label).join(', ') });
  };

  const askLeave = (list: Newsletter[]) =>
    modals.openConfirmModal({
      title: list.length === 1 ? `Unsubscribe from ${label(list[0])}?` : `Unsubscribe from ${list.length} newsletters?`,
      centered: true,
      children: (
        <Stack gap={6}>
          {whatHappens(list).map((t) => (
            <Text key={t} fz={14} c="dimmed">
              {t}
            </Text>
          ))}
        </Stack>
      ),
      labels: { confirm: 'Unsubscribe', cancel: 'Cancel' },
      onConfirm: () => void leave(list),
    });

  const opened = (p: Page) => {
    setPages((l) => l.filter((x) => x !== p));
    void api.post('/newsletters/left', { address: p.letter.address }).then(refresh, () => {});
  };

  const allPicked = shown.length > 0 && shown.every((n) => picked.has(letterKey(n)));
  const names = (ids: number[]) => ids.map(emailOf).filter(Boolean).join(', ');

  return (
    <AppFrame>
      <Box maw={820} mx="auto" px={{ base: 16, md: 32 }} pt={{ base: 12, md: 32 }} pb={32} className="pm-rise">
        <Title order={1} fz={28} mb={8} style={{ letterSpacing: '-0.03em' }}>
          Newsletters
        </Title>
        <Text fz={15} c="dimmed" mb={20}>
          Everyone who sends you newsletters. Leave the ones you don't read.
        </Text>

        {pages.length > 0 && (
          <div className="pm-card pm-letters-open">
            <Text fz={14} fw={600}>
              Finish these on the sender's page
            </Text>
            {pages.map((p) => (
              <Group key={letterKey(p.letter)} justify="space-between" wrap="nowrap" gap={12}>
                <Text fz={14} truncate>
                  {label(p.letter)}
                </Text>
                <Anchor href={p.url} target="_blank" rel="noopener noreferrer" fz={14} style={{ flexShrink: 0 }} onClick={() => opened(p)} onAuxClick={() => opened(p)}>
                  Open page <IconExternalLink size={13} style={{ verticalAlign: -1 }} />
                </Anchor>
              </Group>
            ))}
          </div>
        )}

        {isLoading && (
          <Group gap={10} py={32} justify="center">
            <Loader size="sm" color="gray" />
            <Text fz={14} c="dimmed">
              Looking through your mail…
            </Text>
          </Group>
        )}
        {error && !data && (
          <EmptyState
            icon={<IconAlertCircle size={28} stroke={1.75} />}
            title="Couldn't load newsletters"
            text={(error as Error).message}
            action={
              <button className="pm-chip" onClick={() => refetch()}>
                Try again
              </button>
            }
          />
        )}
        {data && all.length === 0 && <EmptyState icon={<IconNews size={28} stroke={1.75} />} title="No newsletters" text="Senders appear here once your mail has been sorted." />}

        {all.length > 0 && (
          <>
            <div className="pm-letters-bar">
              <Checkbox
                aria-label="Select all"
                checked={allPicked}
                indeterminate={!allPicked && chosen.length > 0}
                onChange={() => setPicked(allPicked ? new Set() : new Set(shown.map(letterKey)))}
              />
              {chosen.length > 0 || busy ? (
                <>
                  <Text fz={14} fw={600} className="pm-num" style={{ flex: 1 }} role="status">
                    {busy ? `Unsubscribing ${busy.done + 1} of ${busy.of}…` : `${chosen.length} selected`}
                  </Text>
                  <Button size="xs" variant="default" disabled={!!busy} onClick={() => openCleanUp(chosen)}>
                    Clean up
                  </Button>
                  <Button size="xs" loading={!!busy} disabled={!leavable.length} onClick={() => askLeave(leavable)}>
                    Unsubscribe{leavable.length !== chosen.length ? ` (${leavable.length})` : ''}
                  </Button>
                </>
              ) : (
                <>
                  <TextInput
                    size="xs"
                    style={{ flex: 1, minWidth: 0 }}
                    aria-label="Find a newsletter"
                    placeholder="Find"
                    leftSection={<IconSearch size={14} />}
                    value={find}
                    onChange={(e) => setFind(e.currentTarget.value)}
                  />
                  <Select
                    size="xs"
                    w={140}
                    aria-label="Sort"
                    allowDeselect={false}
                    value={sort}
                    onChange={(v) => v && setSort(v as LetterSort)}
                    data={[
                      { value: 'most', label: 'Most mail' },
                      { value: 'unread', label: 'Least read' },
                      { value: 'newest', label: 'Newest' },
                    ]}
                  />
                </>
              )}
            </div>
            <div className="pm-card pm-group">
              {shown.map((n) => (
                <div key={letterKey(n)} className="pm-letter" data-picked={picked.has(letterKey(n)) || undefined}>
                  <Checkbox aria-label={`Select ${label(n)}`} checked={picked.has(letterKey(n))} onChange={() => toggle(n)} />
                  <button type="button" className="pm-letter-main" tabIndex={-1} onClick={() => toggle(n)}>
                    <Avatar addr={{ name: n.name, address: n.address }} size={36} />
                    <span className="pm-letter-text">
                      <span className="pm-letter-name">{label(n)}</span>
                      <span className="pm-letter-sub">
                        {n.address}
                        {accounts.length > 1 && emailOf(n.account_id) ? ` · to ${emailOf(n.account_id)}` : ''}
                      </span>
                      <span className="pm-letter-sub pm-num">
                        {n.recent.toLocaleString()} in 90 days · {n.read.toLocaleString()} of {n.count.toLocaleString()} read · last {listDate(n.last)}
                      </span>
                    </span>
                  </button>
                  {n.unsubscribed_at ? (
                    <span className="pm-letter-state" data-warn={stillSending(n) || undefined}>
                      {stillSending(n) ? 'Still sending' : 'Unsubscribed'}
                    </span>
                  ) : n.way ? (
                    <Button size="compact-sm" variant="default" className="pm-letter-leave" disabled={!!busy} onClick={() => askLeave([n])}>
                      Unsubscribe
                    </Button>
                  ) : (
                    <span className="pm-letter-state pm-letter-none">No unsubscribe link</span>
                  )}
                  <Menu position="bottom-end" width={220}>
                    <Menu.Target>
                      <ActionIcon variant="subtle" color="gray" aria-label={`More for ${label(n)}`}>
                        <IconDots size={17} />
                      </ActionIcon>
                    </Menu.Target>
                    <Menu.Dropdown>
                      {n.way && (
                        <Menu.Item disabled={!!busy} leftSection={<IconMailOff size={16} stroke={1.75} />} onClick={() => askLeave([n])}>
                          {n.unsubscribed_at ? 'Unsubscribe again' : 'Unsubscribe'}
                        </Menu.Item>
                      )}
                      <Menu.Item disabled={!n.inbox} leftSection={<IconWash size={16} stroke={1.75} />} onClick={() => openCleanUp([n])}>
                        Clean up…
                      </Menu.Item>
                      <Menu.Item leftSection={<IconArrowsMove size={16} stroke={1.75} />} onClick={() => openMoveSender(n, 'newsletters')}>
                        Move sender…
                      </Menu.Item>
                    </Menu.Dropdown>
                  </Menu>
                </div>
              ))}
              {shown.length === 0 && (
                <Text fz={14} c="dimmed" p={16}>
                  Nothing matches
                </Text>
              )}
            </div>
          </>
        )}
        {!!data?.partial.length && (
          <Text fz={13} c="dimmed" mt={12}>
            For {names(data.partial)}, only the newest 1,000 mails in the inbox were counted.
          </Text>
        )}
        {!!data?.failed.length && (
          <Text fz={13} c="var(--mantine-color-red-text)" mt={12}>
            {names(data.failed)} could not be reached, so its newsletters are missing.
          </Text>
        )}
      </Box>
    </AppFrame>
  );
}
