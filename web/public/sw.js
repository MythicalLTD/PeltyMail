/* PeltyMail service worker: push notifications, notification clicks, app badge, offline shell. */
const CACHE = 'peltymail-shell-v3';
const SHELL = ['/', '/manifest.webmanifest', '/icons/icon-192.png', '/icons/badge-96.png'];
const CF_JUNK = /\/cdn-cgi\/zaraz\/|rocket-loader/i;

function blockedScript() {
  // new Response every time — a body can only be read once
  return new Response('/* blocked by PeltyMail */', {
    status: 200,
    headers: { 'content-type': 'application/javascript; charset=utf-8', 'cache-control': 'max-age=86400' },
  });
}

self.addEventListener('install', (event) => {
  event.waitUntil(caches.open(CACHE).then((c) => c.addAll(SHELL)).then(() => self.skipWaiting()));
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

  if (req.method !== 'GET' || url.origin !== self.location.origin || url.pathname.startsWith('/api/')) return;

  if (req.mode === 'navigate') {
    // network first, fall back to the cached app shell when offline
    event.respondWith(
      fetch(req)
        .then((res) => {
          const copy = res.clone();
          caches.open(CACHE).then((c) => c.put('/', copy));
          return res;
        })
        .catch(() => caches.match('/')),
    );
    return;
  }

  if (url.pathname.startsWith('/assets/') || url.pathname.startsWith('/icons/')) {
    // hashed build assets never change: cache first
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
    data = { title: 'PeltyMail', body: event.data ? event.data.text() : '' };
  }
  const title = data.title || 'PeltyMail';
  const lines = [data.body || ''];
  if (data.to) lines.push('→ ' + data.to);
  if (data.more > 0) lines.push('+' + data.more + ' more');

  event.waitUntil(
    (async () => {
      await self.registration.showNotification(title, {
        body: lines.filter(Boolean).join('\n'),
        tag: data.tag || undefined,
        icon: '/icons/icon-192.png',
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
