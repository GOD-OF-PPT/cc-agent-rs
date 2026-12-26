/* CC-AGENT-RS Zero-Knowledge PWA Shell Service Worker (S-36 / B-04 / B-10)
 * - Network-first for HTML navigation, /wasm/, and versioned static assets.
 * - Strictly NEVER caches or intercepts /ws/e2ee, /relay, /ping, /healthz, or non-GET requests.
 * - Handles content-free Web Push wakeups and routes notification clicks back into the app.
 */

const SHELL_CACHE = 'cc-agent-rs-shell-v1';
const BYPASS_PREFIXES = ['/ws/', '/relay', '/ping', '/healthz'];

self.addEventListener('install', (event) => {
  event.waitUntil(self.skipWaiting());
});

self.addEventListener('activate', (event) => {
  event.waitUntil(
    caches
      .keys()
      .then((keys) =>
        Promise.all(keys.filter((k) => k !== SHELL_CACHE).map((k) => caches.delete(k))),
      )
      .then(() => self.clients.claim()),
  );
});

self.addEventListener('fetch', (event) => {
  const req = event.request;
  if (req.method !== 'GET') return;

  const url = new URL(req.url);
  if (url.origin !== self.location.origin) return;
  if (BYPASS_PREFIXES.some((prefix) => url.pathname.startsWith(prefix))) return;

  const isShellResource =
    req.mode === 'navigate' ||
    url.pathname === '/' ||
    url.pathname.startsWith('/wasm/') ||
    url.pathname.startsWith('/assets/') ||
    url.pathname === '/manifest.webmanifest' ||
    url.pathname === '/icon.svg';

  if (!isShellResource) return;

  event.respondWith(
    fetch(req)
      .then((resp) => {
        if (resp && resp.ok && resp.type === 'basic') {
          const copy = resp.clone();
          event.waitUntil(
            caches
              .open(SHELL_CACHE)
              .then((cache) => cache.put(req, copy))
              .catch(() => {}),
          );
        }
        return resp;
      })
      .catch(async () => {
        const cached = await caches.match(req);
        if (cached) return cached;
        if (req.mode === 'navigate') {
          const fallback = await caches.match('/');
          if (fallback) return fallback;
        }
        return new Response('Offline', { status: 503, statusText: 'Service Unavailable' });
      }),
  );
});

self.addEventListener('push', (event) => {
  // Content-free wakeup notification (zero plaintext prompts/code over push channels, B-04).
  const title = 'CC-AGENT-RS';
  const body = '有新的待处理审批或任务进展，点击打开加密控制台查看。';
  event.waitUntil(
    self.registration.showNotification(title, {
      body,
      icon: '/icon.svg',
      badge: '/icon.svg',
      tag: 'cc-agent-rs-wakeup',
      renotify: true,
      data: { url: '/' },
    }),
  );
});

self.addEventListener('notificationclick', (event) => {
  event.notification.close();
  const rawUrl = event.notification.data && event.notification.data.url;
  let targetUrl = '/';
  if (typeof rawUrl === 'string' && rawUrl.startsWith('/') && !rawUrl.startsWith('//')) {
    try {
      const parsed = new URL(rawUrl, self.location.origin);
      if (parsed.origin === self.location.origin) {
        targetUrl = `${parsed.pathname}${parsed.search}${parsed.hash}`;
      }
    } catch {
      targetUrl = '/';
    }
  }
  event.waitUntil(
    self.clients.matchAll({ type: 'window', includeUncontrolled: true }).then((clients) => {
      for (const client of clients) {
        if ('focus' in client) {
          return client.focus();
        }
      }
      if (self.clients.openWindow) {
        return self.clients.openWindow(targetUrl);
      }
      return undefined;
    }),
  );
});
