import { LANGUAGES } from './languages';
import type { Ask } from './worker';

let worker: Worker | null = null;
let next = 1;
const waiting = new Map<number, { resolve: (v: never) => void; reject: (e: Error) => void }>();

type Question = Ask extends infer A ? (A extends Ask ? Omit<A, 'id'> : never) : never;

function ask<T>(message: Question): Promise<T> {
  if (!worker) {
    worker = new Worker(new URL('./worker.ts', import.meta.url), { type: 'module' });
    worker.onmessage = (e: MessageEvent<{ id: number; result: never; error?: string }>) => {
      const w = waiting.get(e.data.id);
      waiting.delete(e.data.id);
      if (e.data.error) w?.reject(new Error(e.data.error));
      else w?.resolve(e.data.result);
    };
    worker.onerror = () => {
      waiting.forEach((w) => w.reject(new Error('The spelling checker could not start')));
      waiting.clear();
      worker = null;
    };
  }
  const id = next++;
  return new Promise<T>((resolve, reject) => {
    waiting.set(id, { resolve: resolve as (v: never) => void, reject });
    worker!.postMessage({ ...message, id });
  });
}

/** Spelling in some languages at once: a word is fine when one of them knows it. */
export class Checker {
  private known = new Map<string, boolean>();
  private ready: Promise<unknown> | null = null;
  private own: Set<string>;

  constructor(
    readonly langs: string[],
    own: string[],
  ) {
    this.own = new Set(own.map((w) => w.toLowerCase()));
  }

  private load() {
    this.ready ??= Promise.all(
      this.langs.map(async (lang) => {
        const [aff, dic] = await LANGUAGES[lang]!.files();
        return { lang, aff: new URL(aff, location.href).href, dic: new URL(dic, location.href).href };
      }),
    ).then((dictionaries) => ask({ type: 'load', dictionaries }));
    this.ready.catch(() => (this.ready = null)); // offline, perhaps: try again later
    return this.ready;
  }

  /** undefined = not looked up yet */
  isWrong(word: string): boolean | undefined {
    if (this.own.has(word.toLowerCase())) return false;
    const ok = this.known.get(word);
    return ok === undefined ? undefined : !ok;
  }

  async look(words: string[]) {
    const fresh = [...new Set(words)].filter((w) => !this.known.has(w));
    if (!fresh.length) return;
    await this.load();
    const ok = await ask<boolean[]>({ type: 'check', langs: this.langs, words: fresh });
    fresh.forEach((w, i) => this.known.set(w, ok[i]!));
  }

  suggest(word: string): Promise<string[]> {
    return ask({ type: 'suggest', langs: this.langs, word });
  }

  accept(word: string) {
    this.own.add(word.toLowerCase());
  }
}
