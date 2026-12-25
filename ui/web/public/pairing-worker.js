// Answers all requests in its scope with an empty page. The requests contain the pairing cookie,
// so they must not reach the server. `pairing-cookie.ts` registers this worker.

self.addEventListener("fetch", (event) => {
  event.respondWith(
    new Response("<!doctype html><title>Pairing</title>", {
      headers: { "Content-Type": "text/html" },
    }),
  );
});
