const CACHE_NAME = 'iqra-digital-v1';
const STATIC_ASSETS = [
  '/',
  '/makhraj',
  '/static/css/app.css',
  '/static/js/htmx.min.js',
  '/static/js/audio-player.js',
  '/static/fonts/ScheherazadeNew-Regular.woff2',
  '/static/fonts/ScheherazadeNew-Bold.woff2',
  '/static/fonts/PlusJakartaSans-Regular.woff2',
  '/static/fonts/PlusJakartaSans-SemiBold.woff2',
  '/static/fonts/PlusJakartaSans-Bold.woff2',
  '/static/icon.svg',
  '/manifest.json'
];

self.addEventListener('install', (event) => {
  event.waitUntil(
    caches.open(CACHE_NAME).then((cache) => cache.addAll(STATIC_ASSETS)).then(() => self.skipWaiting())
  );
});

self.addEventListener('activate', (event) => {
  event.waitUntil(
    caches.keys().then((keys) =>
      Promise.all(keys.filter((k) => k !== CACHE_NAME).map((k) => caches.delete(k)))
    ).then(() => self.clients.claim())
  );
});

self.addEventListener('fetch', (event) => {
  const req = event.request;
  if (req.method !== 'GET') return;

  const url = new URL(req.url);
  if (url.pathname.startsWith('/static/') || url.pathname.startsWith('/api/audio/')) {
    event.respondWith(
      caches.match(req).then((cached) => {
        if (cached) return cached;
        return fetch(req).then((resp) => {
          if (resp.ok) {
            const clone = resp.clone();
            caches.open(CACHE_NAME).then((cache) => cache.put(req, clone));
          }
          return resp;
        });
      })
    );
    return;
  }

  // Network-first for HTML/HTMX pages so progress stays fresh, cache fallback when offline
  event.respondWith(
    fetch(req)
      .then((resp) => {
        if (resp.ok && !req.headers.get('HX-Request')) {
          const clone = resp.clone();
          caches.open(CACHE_NAME).then((cache) => cache.put(req, clone));
        }
        return resp;
      })
      .catch(() => caches.match(req))
  );
});
