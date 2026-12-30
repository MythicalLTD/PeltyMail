import { useQuery } from '@tanstack/react-query';
import { api, ApiError } from './api';

export interface ProviderInfo {
  kind: 'openai' | 'anthropic';
  base_url: string;
  model: string;
  has_key: boolean;
  embed_model: string;
  embed_url: string;
  has_embed_key: boolean;
}

export interface AiPrefs {
  /** use the own provider instead of the server's */
  own: boolean;
  instructions: string;
  language: string;
  /** which mails get a summary when they are opened */
  summaries: 'all' | 'long' | 'off';
  semantic: boolean;
  tools: string[];
}

export interface AiSettings {
  enabled: boolean;
  ready: boolean;
  problem: string | null;
  can_embed: boolean;
  prefs: AiPrefs;
  provider: ProviderInfo;
  own_allowed: boolean;
  private_allowed: boolean;
  server: { offered: boolean; model: string | null };
  index: { done: number; total: number; error: string | null };
  admin: { enabled: boolean; provider: ProviderInfo; own_keys: boolean; own_private: boolean } | null;
}

export interface MailRef {
  account_id: number;
  folder: string;
  uid: number;
}

export type Item =
  | { kind: 'user'; text: string }
  | { kind: 'text'; text: string }
  | {
      kind: 'tool';
      id: string;
      name: string;
      args: Record<string, unknown>;
      status: 'running' | 'done' | 'error' | 'ask' | 'declined';
      result: string;
      title?: string | null;
      lines?: string[] | null;
    };

export interface ChatInfo {
  id: number;
  title: string;
  updated_at: number;
}

export const useAi = (poll = false) =>
  useQuery({ queryKey: ['ai'], queryFn: () => api.get<AiSettings>('/ai/settings'), staleTime: 60_000, refetchInterval: poll ? 5000 : false });

type Event =
  | { type: 'chat'; id: number; title: string | null }
  | { type: 'text'; text: string }
  | { type: 'tool'; id: string; name: string; args: Record<string, unknown> }
  | { type: 'tool_done'; id: string; status: 'done' | 'error' | 'declined'; result: string }
  | { type: 'ask'; id: string; title: string; lines: string[] }
  | { type: 'plain' }
  | { type: 'error'; message: string }
  | { type: 'end' };

/** Posts and reads the answer while it is being written. Aborting stops the assistant. */
export async function stream(path: string, body: unknown, signal: AbortSignal, on: (e: Event) => void) {
  const res = await fetch(`/api${path}`, {
    method: 'POST',
    credentials: 'same-origin',
    headers: { 'content-type': 'application/json' },
    body: JSON.stringify(body),
    signal,
  });
  if (!res.ok || !res.body) {
    const data = await res.json().catch(() => null);
    throw new ApiError(res.status, data?.error || `Request failed (${res.status})`);
  }
  const reader = res.body.pipeThrough(new TextDecoderStream()).getReader();
  let rest = '';
  let ended = false;
  for (;;) {
    const { value, done } = await reader.read();
    if (done) break;
    rest += value;
    const parts = rest.split('\n\n');
    rest = parts.pop()!;
    for (const part of parts) {
      const data = part
        .split('\n')
        .filter((l) => l.startsWith('data:'))
        .map((l) => l.slice(5).trimStart())
        .join('\n');
      if (!data) continue; // only there to keep the connection open
      const e = JSON.parse(data) as Event;
      ended ||= e.type === 'end';
      on(e);
    }
  }
  if (!ended) throw new Error('The connection was lost.');
}

/** What an event changes in the conversation. */
export function apply(items: Item[], e: Event): Item[] {
  const change = (id: string, patch: Partial<Extract<Item, { kind: 'tool' }>>) =>
    items.map((i) => (i.kind === 'tool' && i.id === id ? { ...i, ...patch } : i));
  switch (e.type) {
    case 'text': {
      const last = items[items.length - 1];
      if (last?.kind === 'text') return [...items.slice(0, -1), { ...last, text: last.text + e.text }];
      return [...items, { kind: 'text', text: e.text }];
    }
    case 'tool':
      return [...items, { kind: 'tool', id: e.id, name: e.name, args: e.args, status: 'running', result: '' }];
    case 'tool_done':
      return change(e.id, { status: e.status, result: e.result });
    case 'ask':
      return change(e.id, { status: 'ask', title: e.title, lines: e.lines });
    default:
      return items;
  }
}
