/* PeltyMail service worker: push notifications, notification clicks, app badge, offline shell, share target. */
const CACHE = 'peltymail-shell-v6';
const SHARE_CACHE = 'peltymail-share-v1';
const SHARE_KEY = '/__pending_share';
const SHELL = ['/', '/icons/icon-192.png', '/icons/badge-96.png', '/brand/logo-mono-dark.png', '/brand/logo-mono-light.png'];
const CF_JUNK = /\/cdn-cgi\/zaraz\/|rocket-loader/i;

function bufToB64(buf) {
  const u8 = new Uint8Array(buf);
  let s = '';
  const chunk = 0x8000;
  for (let i = 0; i < u8.length; i += chunk) {
    s += String.fromCharCode.apply(null, u8.subarray(i, i + chunk));
  }
  return btoa(s);
}

async function storeSharePayload(formData) {
  const files = [];
  for (const entry of formData.getAll('files')) {
    if (!(entry instanceof File) || !entry.size) continue;
    // Cap a single shared attachment at 8 MB so we don't blow IDB/cache.
    if (entry.size > 8 * 1024 * 1024) continue;
    const data = bufToB64(await entry.arrayBuffer());
    files.push({
      filename: entry.name || 'shared',
      content_type: entry.type || 'application/octet-stream',
      data,
      size: entry.size,
    });
  }
  const payload = {
    title: String(formData.get('title') || ''),
    text: String(formData.get('text') || ''),
    url: String(formData.get('url') || ''),
    files,
  };
  const cache = await caches.open(SHARE_CACHE);
  await cache.put(SHARE_KEY, new Response(JSON.stringify(payload), { headers: { 'content-type': 'application/json' } }));
}

function blockedScript() {
  // new Response every time — a body can only be read once
  return new Response('/* blocked by PeltyMail */', {
    status: 200,
    headers: { 'content-type': 'application/javascript; charset=utf-8', 'cache-control': 'max-age=86400' },
  });
}

async function cachedShell() {
  const cache = await caches.open(CACHE);
  return (await cache.match('/')) || (await cache.match('/index.html')) || Response.error();
}

async function notificationIcon() {
  try {
    const r = await fetch('/api/branding/icon', { credentials: 'same-origin' });
    if (r.ok && r.status !== 204) return '/api/branding/icon';
  } catch (e) {
    /* fall through */
  }
  return '/icons/icon-192.png';
}

self.addEventListener('install', (event) => {
  event.waitUntil(
    caches
      .open(CACHE)
      .then((c) => c.addAll(SHELL.map((u) => new Request(u, { cache: 'reload' }))))
      .catch(() => undefined)
      .then(() => self.skipWaiting()),
  );
});

self.addEventListener('activate', (event) => {
  event.waitUntil(
    caches
      .keys()
      .then((keys) => Promise.all(keys.filter((k) => k !== CACHE).map((k) => caches.delete(k))))
      .then(() => self.clients.claim()),
  );
});

self.addEventListener('fetch', (event) => {
  const req = event.request;
  const url = new URL(req.url);

  // Cloudflare Zaraz + Rocket Loader: drop at the SW so they never run
  if (url.origin === self.location.origin && CF_JUNK.test(url.pathname + url.search)) {
    event.respondWith(blockedScript());
    return;
  }

  // Web Share Target: stash multipart payload, then open Compose.
  if (url.origin === self.location.origin && url.pathname === '/share' && req.method === 'POST') {
    event.respondWith(
      (async () => {
        try {
          const formData = await req.formData();
          await storeSharePayload(formData);
        } catch (e) {
          /* still redirect so the app opens */
        }
        return Response.redirect('/?share=1', 303);
      })(),
    );
    return;
  }

  if (req.method !== 'GET' || url.origin !== self.location.origin || url.pathname.startsWith('/api/')) return;

  if (req.mode === 'navigate') {
    // network first, fall back to the cached app shell when offline
    event.respondWith(
      fetch(req)
        .then((res) => {
          if (res.ok) {
            const copy = res.clone();
            caches.open(CACHE).then((c) => {
              c.put('/', copy);
              c.put(req, res.clone()).catch(() => undefined);
            });
          }
          return res;
        })
        .catch(() => cachedShell()),
    );
    return;
  }

  // Dynamic branding manifest: always network-first
  if (url.pathname.endsWith('.webmanifest')) {
    event.respondWith(
      fetch(req)
        .then((res) => {
          if (res.ok) {
            const copy = res.clone();
            caches.open(CACHE).then((c) => c.put(req, copy));
          }
          return res;
        })
        .catch(() => caches.match(req).then((hit) => hit || Response.error())),
    );
    return;
  }

  if (url.pathname.startsWith('/assets/') || url.pathname.startsWith('/icons/') || url.pathname.startsWith('/brand/')) {
    // hashed build assets / brand never change for a given URL: cache first
    event.respondWith(
      caches.match(req).then(
        (hit) =>
          hit ||
          fetch(req).then((res) => {
            if (res.ok) {
              const copy = res.clone();
              caches.open(CACHE).then((c) => c.put(req, copy));
            }
            return res;
          }),
      ),
    );
  }
});

async function updateBadge() {
  if (!self.navigator || !('setAppBadge' in self.navigator)) return;
  try {
    const n = (await self.registration.getNotifications()).length;
    if (n > 0) await self.navigator.setAppBadge(n);
    else await self.navigator.clearAppBadge();
  } catch (e) {
    /* badging not supported */
  }
}

self.addEventListener('push', (event) => {
  let data = {};
  try {
    data = event.data ? event.data.json() : {};
  } catch (e) {
    data = { title: 'Mail', body: event.data ? event.data.text() : '' };
  }
  const title = data.title || 'Mail';
  const lines = [data.body || ''];
  if (data.to) lines.push('→ ' + data.to);
  if (data.more > 0) lines.push('+' + data.more + ' more');

  event.waitUntil(
    (async () => {
      const icon = data.icon || (await notificationIcon());
      await self.registration.showNotification(title, {
        body: lines.filter(Boolean).join('\n'),
        tag: data.tag || undefined,
        icon,
        badge: '/icons/badge-96.png',
        timestamp: Date.now(),
        data: { url: data.url || '/' },
      });
      await updateBadge();
      const clients = await self.clients.matchAll({ type: 'window', includeUncontrolled: true });
      clients.forEach((c) => c.postMessage({ type: 'push', data }));
    })(),
  );
});

self.addEventListener('notificationclick', (event) => {
  event.notification.close();
  const url = (event.notification.data && event.notification.data.url) || '/';
  event.waitUntil(
    (async () => {
      const clients = await self.clients.matchAll({ type: 'window', includeUncontrolled: true });
      for (const c of clients) {
        if (new URL(c.url).origin === self.location.origin && 'focus' in c) {
          await c.focus();
          c.postMessage({ type: 'navigate', url });
          await updateBadge();
          return;
        }
      }
      await self.clients.openWindow(url);
      await updateBadge();
    })(),
  );
});

self.addEventListener('notificationclose', (event) => {
  event.waitUntil(updateBadge());
});

// Browsers may rotate subscriptions; re-register silently.
self.addEventListener('pushsubscriptionchange', (event) => {
  event.waitUntil(
    (async () => {
      const res = await fetch('/api/push/key', { credentials: 'include' });
      const { public_key } = await res.json();
      const key = Uint8Array.from(atob(public_key.replace(/-/g, '+').replace(/_/g, '/')), (c) => c.charCodeAt(0));
      const sub = await self.registration.pushManager.subscribe({ userVisibleOnly: true, applicationServerKey: key });
      await fetch('/api/push/subscribe', {
        method: 'POST',
        credentials: 'include',
        headers: { 'content-type': 'application/json' },
        body: JSON.stringify(sub.toJSON()),
      });
    })(),
  );
});

self.addEventListener('message', (event) => {
  if (event.data && event.data.type === 'clear-badge') {
    event.waitUntil(
      (async () => {
        const notes = await self.registration.getNotifications();
        notes.forEach((n) => n.close());
        await updateBadge();
      })(),
    );
  }
});
