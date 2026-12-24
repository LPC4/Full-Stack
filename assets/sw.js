const CACHE_NAME = "full-stack-pwa-v8";

const APP_SHELL = [
    "./",
    "./index.html",
    "./full_stack.js",
    "./full_stack_bg.wasm",
    "./github-dark.css",
    "./header.css",
    "./IBMPlexSans-Regular.woff2",
    "./IBMPlexMono-Regular.woff2",
    "./IBMPlexMono-SemiBold.woff2",
    "./manifest.json",
    "./icon/icon.png"
];

// Install the current app shell and immediately activate this worker.
self.addEventListener("install", (event) => {
  event.waitUntil(caches.open(CACHE_NAME).then((cache) => cache.addAll(APP_SHELL)));
  self.skipWaiting();
});

// Drop old caches so clients stop seeing stale builds.
self.addEventListener("activate", (event) => {
  event.waitUntil(
    caches
      .keys()
      .then((keys) =>
        Promise.all(keys
          .filter((key) => key.startsWith("full-stack-pwa-") && key !== CACHE_NAME)
          .map((key) => caches.delete(key)))
      )
      .then(() => self.clients.claim())
  );
});

// Prefer network so new deploys appear quickly; fall back to cache when offline.
self.addEventListener("fetch", (event) => {
  if (event.request.method !== "GET") {
    return;
  }

  // Guide and repository assets must never fall back to the IDE app shell.
  const pathname = new URL(event.request.url).pathname;
  if (pathname.includes("/guide/") || pathname.includes("/_source/")) {
    return;
  }

  event.respondWith(
    fetch(event.request)
      .then((response) => {
        if (response && response.status === 200 && event.request.url.startsWith(self.location.origin)) {
          const responseClone = response.clone();
          caches.open(CACHE_NAME).then((cache) => cache.put(event.request, responseClone));
        }
        return response;
      })
      .catch(() =>
        caches.match(event.request).then((cached) => {
          if (cached) {
            return cached;
          }
          if (event.request.mode === "navigate") {
            return caches.match("./index.html");
          }
          return Promise.reject(new Error("Resource unavailable offline"));
        })
      )
  );
});
