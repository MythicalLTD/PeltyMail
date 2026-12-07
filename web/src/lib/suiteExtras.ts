/** Suite polish helpers: unsubscribe, lookalike domains, i18n stub, mail merge. */

const LOOKALIKES: Record<string, string[]> = {
  'google.com': ['g00gle.com', 'googlе.com', 'googIe.com'],
  'microsoft.com': ['microsft.com', 'rnicrosoft.com'],
  'apple.com': ['appIe.com', 'аpple.com'],
  'paypal.com': ['paypa1.com', 'paypai.com'],
};

export function lookalikeWarning(fromAddress: string | undefined | null, knownDomains: string[]): string | null {
  if (!fromAddress || !fromAddress.includes('@')) return null;
  const domain = fromAddress.split('@').pop()?.toLowerCase() || '';
  for (const [real, fakes] of Object.entries(LOOKALIKES)) {
    if (fakes.some((f) => domain === f || domain.endsWith(`.${f}`))) {
      return `Sender domain looks like a lookalike of ${real}`;
    }
  }
  for (const known of knownDomains) {
    const k = known.toLowerCase();
    if (!k || domain === k) continue;
    if (domain.replace(/0/g, 'o').replace(/1/g, 'l') === k.replace(/0/g, 'o').replace(/1/g, 'l') && domain !== k) {
      return `Sender domain “${domain}” is similar to “${k}”`;
    }
  }
  return null;
}

/** Parse List-Unsubscribe style URLs from a raw header value or body sniff. */
export function extractListUnsubscribe(headersOrBody: string | undefined | null): string | null {
  if (!headersOrBody) return null;
  const m = headersOrBody.match(/list-unsubscribe:\s*[<"]?(https?:\/\/[^>\s"]+)/i)
    || headersOrBody.match(/https?:\/\/[^\s"'<>]+unsubscribe[^\s"'<>]*/i);
  return m?.[1] || m?.[0] || null;
}

/** Very small i18n stub — expand with real catalogs later. */
const STRINGS: Record<string, Record<string, string>> = {
  en: {
    inbox: 'Inbox',
    compose: 'Compose',
    calendar: 'Calendar',
    contacts: 'Contacts',
  },
  de: {
    inbox: 'Posteingang',
    compose: 'Verfassen',
    calendar: 'Kalender',
    contacts: 'Kontakte',
  },
};

let locale = (typeof navigator !== 'undefined' && navigator.language?.slice(0, 2)) || 'en';

export function setLocale(code: string) {
  locale = code in STRINGS ? code : 'en';
}

export function t(key: string): string {
  return STRINGS[locale]?.[key] || STRINGS.en[key] || key;
}

/** Replace `{{name}}` / `{{email}}` tokens for a simple mail merge. */
export function mailMerge(template: string, vars: Record<string, string>): string {
  return template.replace(/\{\{\s*(\w+)\s*\}\}/g, (_, k: string) => vars[k] ?? '');
}

export function meetingLinksFromText(text: string): { label: string; url: string }[] {
  const out: { label: string; url: string }[] = [];
  const patterns: [RegExp, string][] = [
    [/https?:\/\/meet\.google\.com\/[a-z0-9-]+/gi, 'Google Meet'],
    [/https?:\/\/[\w.-]*zoom\.us\/j\/\d+[^\s]*/gi, 'Zoom'],
    [/https?:\/\/teams\.microsoft\.com\/l\/meetup-join\/[^\s]+/gi, 'Microsoft Teams'],
  ];
  for (const [re, label] of patterns) {
    for (const m of text.matchAll(re)) {
      out.push({ label, url: m[0] });
    }
  }
  return out;
}
