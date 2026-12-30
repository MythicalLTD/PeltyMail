export interface Word {
  from: number;
  text: string;
}

const WORD = /\p{L}[\p{L}\p{M}]*(?:['’\-]\p{L}[\p{L}\p{M}]*)*['’]?/gu;
/** Addresses, links, file names and @people are not prose. */
const NOT_PROSE = /(?:https?:\/\/|www\.)\S+|\S+@\S+|@\S+|\{\{.*?\}\}|\S*[\p{L}\d][._/\\]\p{L}\S*|\S*\d\S*/gu;

/** The words of a line that are worth checking. */
export function wordsOf(line: string): Word[] {
  const text = line.replace(NOT_PROSE, (m) => ' '.repeat(m.length));
  const out: Word[] = [];
  for (const m of text.matchAll(WORD)) {
    const word = m[0].replace(/['’]$/, '');
    if (word.length < 2 || word.length > 60) continue;
    if (word === word.toUpperCase()) continue; // PDF, GmbH stays
    out.push({ from: m.index, text: word });
  }
  return out;
}
