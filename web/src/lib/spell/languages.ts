type Files = () => Promise<[string, string]>;

// The packages only export a loader for Node, so the files are named by their place.
const FILES = import.meta.glob<string>('../../../node_modules/dictionary-*/index.{aff,dic}', { query: '?url', import: 'default' });

/** Dictionaries are fetched when a language is used, then kept by the browser. */
const language = (id: string, name: string): [string, { name: string; files: Files }] => {
  const at = `../../../node_modules/dictionary-${id}/index`;
  return [id, { name, files: () => Promise.all([FILES[`${at}.aff`]!(), FILES[`${at}.dic`]!()]) }];
};

export const LANGUAGES: Record<string, { name: string; files: Files }> = Object.fromEntries([
  language('en', 'English (US)'),
  language('en-gb', 'English (UK)'),
  language('de', 'German (Deutsch)'),
  language('de-at', 'German, Austria (Österreich)'),
  language('bg', 'Bulgarian (Български)'),
  language('ca', 'Catalan (Català)'),
  language('hr', 'Croatian (Hrvatski)'),
  language('cs', 'Czech (Čeština)'),
  language('da', 'Danish (Dansk)'),
  language('nl', 'Dutch (Nederlands)'),
  language('et', 'Estonian (Eesti)'),
  language('fr', 'French (Français)'),
  language('el', 'Greek (Ελληνικά)'),
  language('hu', 'Hungarian (Magyar)'),
  language('it', 'Italian (Italiano)'),
  language('lv', 'Latvian (Latviešu)'),
  language('lt', 'Lithuanian (Lietuvių)'),
  language('nb', 'Norwegian (Norsk bokmål)'),
  language('pl', 'Polish (Polski)'),
  language('pt', 'Portuguese, Brazil (Português)'),
  language('pt-pt', 'Portuguese, Portugal (Português)'),
  language('ro', 'Romanian (Română)'),
  language('ru', 'Russian (Русский)'),
  language('sk', 'Slovak (Slovenčina)'),
  language('sl', 'Slovenian (Slovenščina)'),
  language('es', 'Spanish (Español)'),
  language('sv', 'Swedish (Svenska)'),
  language('tr', 'Turkish (Türkçe)'),
  language('uk', 'Ukrainian (Українська)'),
]);

/** "" follows the browser, "off" is none. */
export function chosenLanguages(pref: string | undefined): string[] {
  if (pref === 'off') return [];
  const wanted = pref
    ? pref.split(',')
    : navigator.languages.map((l) => {
        const low = l.toLowerCase();
        if (low in LANGUAGES) return low;
        const short = low.split('-')[0]!;
        return short === 'no' ? 'nb' : short;
      });
  return [...new Set(wanted)].filter((l) => l in LANGUAGES);
}
