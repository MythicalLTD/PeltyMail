/** Reads what a mailto: link asks for (RFC 6068). */
export function parseMailto(link: string): { to: string[]; cc: string[]; bcc: string[]; subject: string; body: string } {
  const out = { to: [] as string[], cc: [] as string[], bcc: [] as string[], subject: '', body: '' };
  const [path = '', query = ''] = link.replace(/^mailto:/i, '').split(/\?(.*)/s);
  const text = (s: string) => {
    try {
      return decodeURIComponent(s);
    } catch {
      return s;
    }
  };
  const list = (s: string) => s.split(',').map((a) => text(a).trim()).filter(Boolean);
  out.to.push(...list(path));
  for (const part of query.split('&')) {
    const i = part.indexOf('=');
    if (i < 0) continue;
    const value = part.slice(i + 1);
    switch (part.slice(0, i).toLowerCase()) {
      case 'to':
        out.to.push(...list(value));
        break;
      case 'cc':
        out.cc.push(...list(value));
        break;
      case 'bcc':
        out.bcc.push(...list(value));
        break;
      case 'subject':
        out.subject = text(value);
        break;
      case 'body':
        out.body = text(value);
        break;
    }
  }
  return out;
}
