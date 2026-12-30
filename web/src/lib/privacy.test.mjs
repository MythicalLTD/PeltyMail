import test from 'node:test';
import assert from 'node:assert/strict';
import { cleanText, cleanUrl, isCounted, trackerOf } from './privacy.ts';

test('links lose the labels and nothing else', () => {
  const same = (u) => assert.equal(cleanUrl(u), u);
  assert.equal(cleanUrl('https://a.test/p?utm_source=x&id=5&fbclid=z#top'), 'https://a.test/p?id=5#top');
  assert.equal(cleanUrl('https://a.test/p?utm_source=x&utm_medium=y'), 'https://a.test/p');
  // written unusually, kept as it was
  assert.equal(cleanUrl('https://a.test/%7Ex?q=a+b%20c&mc_eid=1&e&k=%C3%A9'), 'https://a.test/%7Ex?q=a+b%20c&e&k=%C3%A9');
  same('https://a.test/p?q=utm_source');
  same('https://a.test/?s=words&t=5');
  assert.equal(cleanUrl('https://x.com/a/status/1?s=20&t=abc'), 'https://x.com/a/status/1');
  assert.equal(cleanUrl('https://youtu.be/abc?si=1&t=42'), 'https://youtu.be/abc?t=42');
  // must not break
  same('https://a.test/unsubscribe?u=1&utm_source=x');
  same('https://s3.test/f?X-Amz-Signature=abc&utm_source=x');
  same('https://a.test/login?token=abc&utm_source=x');
  same('mailto:a@b.test?subject=utm_source=1');
  same('/relative?utm_source=x');
});

test('links that name their target lead there', () => {
  assert.equal(cleanUrl('https://www.google.com/url?q=https://a.test/x%3Futm_source%3Dy%26b%3D1&sa=D'), 'https://a.test/x?b=1');
  assert.equal(cleanUrl('https://l.facebook.com/l.php?u=https%3A%2F%2Fa.test%2F&h=AT1'), 'https://a.test/');
  assert.equal(cleanUrl('https://abc.r.us-east-1.awstrack.me/L0/https:%2F%2Fa.test%2Fx%3Fb=1/1/0100/sig=5'), 'https://a.test/x?b=1');
  const p = Buffer.from(JSON.stringify({ s: 'x', v: 1, p: JSON.stringify({ u: 1, url: 'https://a.test/y' }) })).toString('base64url');
  assert.equal(cleanUrl(`https://mandrillapp.com/track/click/1/a.test?p=${p}`), 'https://a.test/y');
  // never to something that is not a web page
  const bad = 'https://www.google.com/url?q=javascript:alert(1)';
  assert.equal(cleanUrl(bad), bad);
  const broken = 'https://mandrillapp.com/track/click/1/a.test?p=%%%';
  assert.equal(cleanUrl(broken), broken);
  // protection of the reader's own company stays
  const safe = 'https://eur01.safelinks.protection.outlook.com/?url=https%3A%2F%2Fa.test&data=05';
  assert.equal(cleanUrl(safe), safe);
});

test('pixels are told from pictures', () => {
  assert.equal(trackerOf('https://x.us5.list-manage.com/track/open.php?u=1&id=2')?.name, 'Mailchimp');
  assert.equal(trackerOf('http://u123.ct.sendgrid.net/wf/open?upn=abc')?.name, 'SendGrid');
  assert.equal(trackerOf('//mailtrack.io/trace/mail/abc.png')?.name, 'Mailtrack');
  assert.equal(trackerOf('https://abc.r.us-east-1.awstrack.me/I0/0100/sig=5')?.name, 'Amazon SES');
  for (const u of ['https://mcusercontent.com/1/images/a.png', 'https://a.test/open/logo.png', 'https://cdn.sendgrid.net/a.png', 'data:image/png;base64,AA', 'https://substackcdn.com/image/fetch/a.png']) assert.equal(trackerOf(u), null, u);
  assert.ok(isCounted('https://u1.ct.sendgrid.net/ls/click?upn=abc') && !isCounted('https://a.test/tools/click'));
});

test('text keeps its punctuation', () => {
  assert.equal(cleanText('See (https://a.test/?utm_source=x), or https://a.test/b?utm_id=1.\nBye'), 'See (https://a.test/), or https://a.test/b.\nBye');
});
