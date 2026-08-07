// background.js — FlatForge extension background script
//
// Runs as a service worker on Chrome and as an event page on Firefox
// (see manifest.json vs manifest.firefox.json). Responsible for:
//  - handshaking with the daemon (fetching the token)
//  - proxying requests from popup.js to the daemon via fetch()
//
// The token is cached in storage.session so we don't request it on
// every click — but on a 401 we always re-handshake.

// Cross-browser API: Firefox exposes the promise-based `browser`
// namespace; Chrome (MV3) only exposes the callback-based `chrome`
// namespace, but the subset of APIs used here (storage.session,
// runtime.onMessage/sendMessage) is promise-friendly enough in both
// to use directly through this single alias.
const api = typeof browser !== "undefined" ? browser : chrome;

const DAEMON_BASE = "http://127.0.0.1:47821";

async function getToken(forceRefresh = false) {
  if (!forceRefresh) {
    const cached = await api.storage.session.get("flatforgeToken");
    if (cached.flatforgeToken) return cached.flatforgeToken;
  }
  const res = await fetch(`${DAEMON_BASE}/handshake`);
  if (!res.ok) throw new Error("handshake failed: is the daemon running?");
  const data = await res.json();
  await api.storage.session.set({ flatforgeToken: data.token });
  return data.token;
}

async function daemonRequest(path, options = {}) {
  const needsAuth = options.method && options.method !== "GET";
  const headers = { "Content-Type": "application/json", ...(options.headers || {}) };

  if (needsAuth) {
    headers["X-FlatForge-Token"] = await getToken();
  }

  let res = await fetch(`${DAEMON_BASE}${path}`, { ...options, headers });

  // the token may have expired (daemon restarted) — refresh once
  if (res.status === 401) {
    headers["X-FlatForge-Token"] = await getToken(true);
    res = await fetch(`${DAEMON_BASE}${path}`, { ...options, headers });
  }

  if (!res.ok) {
    const text = await res.text().catch(() => "");
    throw new Error(`daemon error ${res.status}: ${text}`);
  }

  const contentType = res.headers.get("content-type") || "";
  return contentType.includes("application/json") ? res.json() : res.text();
}

// Single entry point for popup.js via runtime.sendMessage
api.runtime.onMessage.addListener((msg, _sender, sendResponse) => {
  (async () => {
    try {
      switch (msg.type) {
        case "STATUS":
          sendResponse({ ok: true, data: await daemonRequest("/status") });
          break;
        case "LIST":
          sendResponse({ ok: true, data: await daemonRequest("/list") });
          break;
        case "SEARCH":
          sendResponse({
            ok: true,
            data: await daemonRequest(`/search?q=${encodeURIComponent(msg.query)}`),
          });
          break;
        case "INSTALL":
          sendResponse({
            ok: true,
            data: await daemonRequest("/install", {
              method: "POST",
              body: JSON.stringify({ app_id: msg.appId }),
            }),
          });
          break;
        case "UNINSTALL":
          sendResponse({
            ok: true,
            data: await daemonRequest("/uninstall", {
              method: "POST",
              body: JSON.stringify({ app_id: msg.appId }),
            }),
          });
          break;
        case "UPDATE":
          sendResponse({
            ok: true,
            data: await daemonRequest("/update", {
              method: "POST",
              body: JSON.stringify({ app_id: msg.appId || "" }),
            }),
          });
          break;
        default:
          sendResponse({ ok: false, error: "unknown message type" });
      }
    } catch (e) {
      sendResponse({ ok: false, error: e.message });
    }
  })();
  return true; // keep the message channel open for async sendResponse
});
