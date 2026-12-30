// Keeps senders from learning when a mail was opened and what was clicked. All of it happens on
// this device: no list is downloaded and nobody is asked about an address.

export interface Tracker {
  /** the service, or the host if it is not a known one */
  name: string;
  host: string;
}

export interface Protected {
  html: string;
  /** who would have been told that the mail was opened, each once */
  trackers: Tracker[];
  /** how many hidden images were taken out */
  pixels: number;
  /** remote images that are left */
  images: number;
  /** links that lead to the page itself now, or lost their labels */
  cleaned: number;
  /** links that still go through a counter of the sender, as only it knows where they lead */
  counted: number;
}

/* ---------- opened ---------- */

// Tested against "host/path?query". Only addresses made for counting: the same services also
// host the pictures people want to see.
const OPENED: [RegExp, string][] = [
  [/^[^/]*list-manage\.com\/track\/open/i, 'Mailchimp'],
  [/^[^/]*mandrillapp\.com\/track\/open/i, 'Mandrill'],
  [/^[^/]*\/wf\/open\?/i, 'SendGrid'],
  [/^[^/]*(hubspotemail\.net|hubspotlinks\.com|sidekickopen\d*\.com)\//i, 'HubSpot'],
  [/^(track|t)\.hubspot\.com\//i, 'HubSpot'],
  [/^[^/]*awstrack\.me\/(I0|CI0)\//i, 'Amazon SES'],
  [/^[^/]*\/CI0\//, 'Amazon SES'],
  [/^[^/]*pstmrk\.it\/open/i, 'Postmark'],
  [/^[^/]*mailtrack\.io\//i, 'Mailtrack'],
  [/^[^/]*mailfoogae\.appspot\.com\//i, 'Streak'],
  [/^[^/]*(t|app)\.yesware\.com\//i, 'Yesware'],
  [/^[^/]*mixmax\.com\/(api\/)?track/i, 'Mixmax'],
  [/^r\.superhuman\.com\//i, 'Superhuman'],
  [/^[^/]*emltrk\.com\//i, 'Litmus'],
  [/^[^/]*google-analytics\.com\//i, 'Google Analytics'],
  [/^[^/]*doubleclick\.net\//i, 'Google Ads'],
  [/^(www\.)?facebook\.com\/tr[/?]/i, 'Facebook'],
  [/^(www\.)?linkedin\.com\/emimp\//i, 'LinkedIn'],
  [/^[^/]*(klaviyo(mail)?|klclick\d*)\.com\/(open|o)\//i, 'Klaviyo'],
  [/^[^/]*sendib(t|m)\d*\.com\/tr\/op\//i, 'Brevo'],
  [/^[^/]*(cmail\d+|createsend\d*)\.com\/t\/[^?]*-o\//i, 'Campaign Monitor'],
  [/^[^/]*customeriomail\.com\/(e\/)?o\//i, 'Customer.io'],
  [/^[^/]*(exct|exacttarget)\.net\/open\.aspx/i, 'Salesforce'],
  [/^[^/]*\/open\.aspx\?/i, 'Salesforce'],
  [/^[^/]*(mktoresp|marketo)\.(com|net)\//i, 'Marketo'],
  [/^[^/]*intercom[^/]*\/(via\/)?o\?/i, 'Intercom'],
  [/^[^/]*substack\.com\/o\//i, 'Substack'],
  [/^[^/]*(bananatag|getnotify|readnotify|cirrusinsight|contactmonkey|saleshandy|boomerangapp)\.com\//i, ''],
];

function parse(address: string): URL | null {
  const s = address.trim();
  if (!/^(https?:)?\/\//i.test(s)) return null;
  try {
    return new URL(s.startsWith('//') ? `https:${s}` : s);
  } catch {
    return null;
  }
}

/** The service behind an address that only counts opened mails. */
export function trackerOf(address: string): Tracker | null {
  const url = parse(address);
  if (!url) return null;
  const at = url.host + url.pathname + url.search;
  const known = OPENED.find(([re]) => re.test(at));
  return known ? { name: known[1] || url.host, host: url.host } : null;
}

/** Old newsletters use the same plain file everywhere to keep a gap open. */
const isSpacer = (url: URL) => !url.search && /\/(spacer|blank|clear|transparent|trans|space|pixel|1x1)[\w-]*\.(gif|png)$/i.test(url.pathname);

/* ---------- clicked ---------- */

const LABELS =
  /^(utm_\w+|fbclid|gclid|gclsrc|gbraid|wbraid|dclid|msclkid|yclid|twclid|ttclid|igshid|igsh|mc_cid|mc_eid|_hsenc|_hsmi|__hstc|__hssc|__hsfp|hsctatracking|mkt_tok|vero_id|vero_conv|oly_enc_id|oly_anon_id|_kx|ck_subscriber_id|rb_clickid|wickedid|_openstat|ml_subscriber(_hash)?|sfmc_id|sfmc_sub|et_rid|elqtrackid|elqtrack|bbeml|_bta_tid|_bta_c|trk_contact|trk_msg|trk_module|trk_sid|dm_i|epik|s_kwcid|ef_id|_branch_match_id|_branch_referrer|vgo_ee|__s|nr_email_referer|ncid)$/i;

/** Labels only on some sites, where the same name means something else elsewhere. */
const SITE_LABELS: [RegExp, RegExp][] = [
  [/(^|\.)linkedin\.com$/, /^(trk|trkemail|lipi|midsig)$/i],
  [/(^|\.)(youtube\.com|youtu\.be)$/, /^(si|feature|pp)$/i],
  [/(^|\.)spotify\.com$/, /^(si|nd)$/i],
  [/(^|\.)(twitter|x)\.com$/, /^(ref_src|ref_url|s|t|cxt|cn|refsrc)$/i],
  [/(^|\.)amazon\.[a-z.]+$/, /^(ref_|pf_rd_\w+|pd_rd_\w+|sprefix|crid)$/i],
];

/** Addresses that stop working when anything in them changes, or where a mistake would cost. */
const HANDS_OFF = /[?&](signature|sig|hmac|x-amz-signature|x-goog-signature|policy)=|unsubscri|opt-?out|preferences|verif|confirm|password|reset|activat|log-?in|sign-?in|magic|token=/i;

/** Links that say in themselves where they lead: host, path, name of the parameter. */
const WRAPPED: [RegExp, RegExp, string[]][] = [
  [/^(www\.)?google\.[a-z.]+$/, /^\/url$/, ['q', 'url']],
  [/^(l|lm)\.(facebook|instagram|threads)\.(com|net)$/, /^\/(l\.php)?$/, ['u']],
  [/^(www\.)?linkedin\.com$/, /^\/(redir\/redirect|safety\/go)\/?$/, ['url']],
  [/^(www\.)?youtube\.com$/, /^\/redirect$/, ['q']],
  [/^out\.reddit\.com$/, /./, ['url']],
  [/^t\.umblr\.com$/, /^\/redirect$/, ['z']],
];

// Safe Links of Microsoft and URL Defense of Proofpoint stay: they protect, and belong to the
// company of the reader, not to the sender.

/** Still goes through the sender's counter. */
const COUNTED =
  /^[^/]*(list-manage\.com\/track\/click|\/ls\/click\?|hubspotlinks\.com\/|sidekickopen\d*\.com\/|mandrillapp\.com\/track\/click|awstrack\.me\/|klclick\d*\.com\/|pstmrk\.it\/|customeriomail\.com\/e\/c\/|sendib(t|m)\d*\.com\/tr\/cl\/|\/CL0\/|(cmail\d+|createsend\d*)\.com\/t\/|(exct|exacttarget)\.net\/|substack\.com\/redirect\/|mailtrack\.io\/|emltrk\.com\/|mixmax\.com\/|convertkit-mail\d*\.com\/|\/lnk\/|links\.iterable\.com\/)/i;

function target(url: URL): string | null {
  const host = url.host.toLowerCase();
  for (const [h, path, names] of WRAPPED) {
    if (!h.test(host) || !path.test(url.pathname)) continue;
    for (const n of names) {
      const to = url.searchParams.get(n);
      if (to && /^https?:\/\//i.test(to)) return to;
    }
  }
  // Amazon SES: /L0/https:%2F%2Fexample.org%2Fpage/1/…
  const ses = /^\/C?L0\/(https?(?::|%3A)(?:%2F){2}[^/]+)\//i.exec(url.pathname);
  try {
    if (ses) return decodeURIComponent(ses[1]!);
    if (/(^|\.)mandrillapp\.com$/.test(host) && url.pathname.startsWith('/track/click')) {
      const p = url.searchParams.get('p');
      const inner = p && JSON.parse(JSON.parse(atob(p.replace(/-/g, '+').replace(/_/g, '/'))).p);
      if (/^https?:\/\//i.test(inner?.url)) return inner.url;
    }
  } catch {
    /* not what it looked like */
  }
  return null;
}

/** The same page without the parts that say who came and from which mail. */
export function cleanUrl(address: string): string {
  let now = address.trim();
  for (let i = 0; i < 5; i++) {
    const url = parse(now);
    const to = url && target(url);
    if (!to || !parse(to)) break;
    now = to;
  }
  const url = parse(now);
  if (!url || !url.search || HANDS_OFF.test(now)) return now;
  const own = SITE_LABELS.filter(([h]) => h.test(url.hostname)).map(([, re]) => re);
  // cut out of the text, so everything else stays exactly as it was written
  const [, before, query, after] = /^([^?#]*)\?([^#]*)(.*)$/s.exec(now) ?? [];
  if (query === undefined) return now;
  const all = query.split('&');
  const left = all.filter((p) => {
    const name = p.split('=')[0]!;
    return !LABELS.test(name) && !own.some((re) => re.test(name));
  });
  if (left.length === all.length) return now;
  return before + (left.length ? `?${left.join('&')}` : '') + after;
}

export const isCounted = (address: string) => {
  const url = parse(address);
  return !!url && COUNTED.test(url.host + url.pathname + url.search);
};

/** Cleans the links in plain text. */
export const cleanText = (text: string) =>
  text.replace(/https?:\/\/[^\s<>"'`\\]+/gi, (all) => {
    // punctuation after a link belongs to the sentence
    const end = /[.,;:!?)\]}*_]*$/.exec(all)![0];
    return cleanUrl(all.slice(0, all.length - end.length)) + end;
  });

/* ---------- a whole mail ---------- */

const REMOTE = /^\s*(https?:)?\/\//i;

const size = (el: Element, side: 'width' | 'height') => {
  const css = new RegExp(`(?:^|;)\\s*(?:max-)?${side}\\s*:\\s*([\\d.]+)(px)?\\s*(?:!important\\s*)?(?:;|$)`, 'i').exec(el.getAttribute('style') ?? '')?.[1];
  const v = css ?? /^\s*([\d.]+)(px)?\s*$/i.exec(el.getAttribute(side) ?? '')?.[1];
  return v === undefined ? NaN : parseFloat(v);
};

export function protect(html: string, on: { block: boolean; clean: boolean }): Protected {
  const out: Protected = { html, trackers: [], pixels: 0, images: 0, cleaned: 0, counted: 0 };
  // nothing in a template is loaded or run
  const box = document.createElement('template');
  box.innerHTML = html;
  const root = box.content;
  const found = new Map<string, Tracker>();
  const caught = (t: Tracker) => {
    out.pixels++;
    found.set(t.name, t);
  };

  if (on.block) {
    for (const img of root.querySelectorAll('img[src]')) {
      const src = img.getAttribute('src')!;
      const url = parse(src);
      if (!url) continue;
      const known = trackerOf(src);
      const tiny = size(img, 'width') <= 2 && size(img, 'height') <= 2;
      if (!known && !tiny) continue;
      if (known || !isSpacer(url)) caught(known ?? { name: url.host, host: url.host });
      // it keeps its place, so the layout stays as it was
      img.removeAttribute('src');
      img.removeAttribute('alt');
      img.setAttribute('style', `${img.getAttribute('style') ?? ''};visibility:hidden`);
    }
    for (const el of root.querySelectorAll('[background]')) {
      const t = trackerOf(el.getAttribute('background')!);
      if (!t) continue;
      caught(t);
      el.removeAttribute('background');
    }
    const css = (text: string) =>
      text.replace(/(url\(\s*|@import\s+)(["']?)((?:https?:)?\/\/[^"')\s;]+)\2/gi, (all, start: string, q: string, address: string) => {
        const t = trackerOf(address);
        if (!t) return all;
        caught(t);
        return `${start}${q}data:,${q}`;
      });
    for (const el of root.querySelectorAll('[style*="//"]')) {
      const was = el.getAttribute('style')!;
      const now = css(was);
      if (now !== was) el.setAttribute('style', now);
    }
    for (const el of root.querySelectorAll('style')) {
      const now = css(el.textContent ?? '');
      if (now !== el.textContent) el.textContent = now;
    }
  }
  if (on.clean) {
    for (const a of root.querySelectorAll('a[href]')) {
      const was = a.getAttribute('href')!;
      const now = cleanUrl(was);
      if (now !== was.trim()) {
        a.setAttribute('href', now);
        out.cleaned++;
      }
      if (isCounted(now)) out.counted++;
    }
  }
  for (const el of root.querySelectorAll('[src],[background]')) {
    if (REMOTE.test(el.getAttribute('src') ?? el.getAttribute('background') ?? '')) out.images++;
  }
  out.trackers = [...found.values()];
  if (out.pixels || out.cleaned || on.block) out.html = box.innerHTML;
  return out;
}
