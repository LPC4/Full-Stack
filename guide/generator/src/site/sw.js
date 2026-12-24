// Retires the worker from when the IDE was served here. The IDE now registers its own in ide/.
self.addEventListener("install", () => self.skipWaiting());
self.addEventListener("activate", (event) => {
  event.waitUntil(self.registration.unregister());
});
