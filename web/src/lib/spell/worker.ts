/// <reference lib="webworker" />
import { createHunspellFromStrings, type Hunspell } from 'hunspell-wasm';

export type Ask =
  | { id: number; type: 'load'; dictionaries: { lang: string; aff: string; dic: string }[] }
  | { id: number; type: 'check'; langs: string[]; words: string[] }
  | { id: number; type: 'suggest'; langs: string[]; word: string };

const loaded = new Map<string, Hunspell>();

const text = async (url: string) => {
  const res = await fetch(url);
  if (!res.ok) throw new Error(`dictionary: ${res.status}`);
  return res.text();
};

/** A letter that should be double or swapped is the most common mistake, two words in one the rarest. */
function rank(typed: string, idea: string): number {
  const plain = (s: string) => s.toLowerCase().replace(/(.)\1+/gu, '$1');
  const letters = (s: string) => [...s.toLowerCase()].sort().join('');
  if (/[\s-]/.test(idea) && !/[\s-]/.test(typed)) return 2;
  return plain(typed) === plain(idea) || (letters(typed) === letters(idea) && typed[0] === idea[0] && typed.at(-1) === idea.at(-1)) ? 0 : 1;
}

async function handle(m: Ask): Promise<unknown> {
  if (m.type === 'load') {
    for (const d of m.dictionaries) {
      if (loaded.has(d.lang)) continue;
      const [aff, dic] = await Promise.all([text(d.aff), text(d.dic)]);
      loaded.set(d.lang, await createHunspellFromStrings(aff, dic));
    }
    return true;
  }
  const books = m.langs.map((l) => loaded.get(l)).filter((b): b is Hunspell => !!b);
  if (m.type === 'check') return m.words.map((w) => !books.length || books.some((b) => b.testSpelling(w)));
  const lists = books.map((b) => b.getSpellingSuggestions(m.word).sort((x, y) => rank(m.word, x) - rank(m.word, y)));
  // the likely ones of all languages first, then the best of every language
  const ideas = lists.flatMap((l) => l.map((word, i) => ({ word, rank: rank(m.word, word), i })));
  ideas.sort((x, y) => x.rank - y.rank || x.i - y.i);
  return [...new Set(ideas.map((x) => x.word))].slice(0, 6);
}

// one after the other: two loads of the same language would do the work twice
let queue: Promise<unknown> = Promise.resolve();
self.onmessage = (e: MessageEvent<Ask>) => {
  queue = queue
    .then(() => handle(e.data))
    .then(
      (result) => self.postMessage({ id: e.data.id, result }),
      (error: Error) => self.postMessage({ id: e.data.id, error: error.message }),
    );
};
