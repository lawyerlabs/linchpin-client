'use strict';
// Online-first. Only the public offline page and stylesheet are cached.
// Protected pages and API responses are never stored (ADR 0014).
const CACHE = 'linchpin-shell-__VERSION__';
const SHELL = ['/app/offline', '/app/shell.css', '/app/fonts/Geist-Regular.woff2', '/app/fonts/Geist-Medium.woff2', '/app/fonts/Geist-SemiBold.woff2'];
self.addEventListener('install', e => e.waitUntil(caches.open(CACHE).then(c => c.addAll(SHELL))));
self.addEventListener('activate', e => e.waitUntil(
  caches.keys().then(keys => Promise.all(keys.filter(k => k !== CACHE).map(k => caches.delete(k))))
    .then(() => self.clients.claim())));
// A new worker waits until the page asks for it, so active work is not interrupted.
self.addEventListener('message', e => { if (e.data === 'skip-waiting') self.skipWaiting(); });
self.addEventListener('fetch', e => {
  const r = e.request;
  if (r.mode === 'navigate') {
    e.respondWith(fetch(r).catch(() => caches.match('/app/offline')));
  } else if (SHELL.includes(new URL(r.url).pathname)) {
    e.respondWith(fetch(r).catch(() => caches.match(r)));
  }
});
