import { useState } from 'react';
import { Loader } from '@mantine/core';
import { IconRefresh, IconSparkles, IconX } from '@tabler/icons-react';
import { useQuery, useQueryClient } from '@tanstack/react-query';
import { api, type Detail } from '../../lib/api';
import { useAi, type MailRef } from '../../lib/ai';
import { htmlToText } from '../../lib/format';
import { Markdown } from '../Markdown';
import './ai.css';

type Result = { text: string; mails: number };

const textLength = (m: Detail) => (m.text?.trim() || (m.html ? htmlToText(m.html) : '')).length;

/** The short version of a mail and what came before it. */
export function Summary({ at, m, earlier, asked, onClose, onAsk }: { at: MailRef; m: Detail; earlier: number; asked: boolean; onClose: () => void; onAsk: () => void }) {
  const { data: ai } = useAi();
  const qc = useQueryClient();
  const [again, setAgain] = useState(false);
  const which = ai?.ready ? ai.prefs.summaries : 'off';
  const wanted = asked || (which === 'all' && textLength(m) > 0) || (which === 'long' && (earlier >= 2 || textLength(m) > 1500));
  const key = ['ai-summary', at.account_id, at.folder, at.uid];
  const { data, error, isFetching, refetch } = useQuery({
    queryKey: key,
    queryFn: async ({ signal }) => {
      // skipping through mails should not cost a summary each
      if (!asked) await new Promise((r) => setTimeout(r, 600));
      signal.throwIfAborted();
      return api.post<Result>('/ai/summary', at, signal);
    },
    enabled: wanted,
    retry: false,
    staleTime: Infinity,
  });
  if (!wanted) return null;
  const busy = isFetching || again;
  const redo = async () => {
    if (!data) return void refetch();
    setAgain(true);
    try {
      qc.setQueryData(key, await api.post<Result>('/ai/summary', { ...at, again: true }));
    } catch {
      /* the old one is still there */
    } finally {
      setAgain(false);
    }
  };
  return (
    <section className="pm-ai-summary" aria-label="Summary" aria-busy={busy}>
      <div className="pm-ai-card-head">
        <IconSparkles size={15} stroke={1.7} />
        <span>Summary{data && data.mails > 1 ? ` of ${data.mails} mails` : ''}</span>
        {busy ? <Loader size={13} /> : (
          <button type="button" aria-label="Summarize again" title="Summarize again" onClick={() => void redo()}><IconRefresh size={14} stroke={1.8} /></button>
        )}
        <button type="button" aria-label="Hide summary" title="Hide" onClick={onClose}><IconX size={14} stroke={1.8} /></button>
      </div>
      {data ? <Markdown source={data.text} force /> : error ? <p className="pm-ai-field">{(error as Error).message}</p> : <div className="pm-ai-lines"><i /><i /><i /></div>}
      {data && <button type="button" className="pm-ai-ask" onClick={onAsk}>Ask about this mail</button>}
    </section>
  );
}
