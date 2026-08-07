// Cross-browser API alias — see background.js for details.
const api = typeof browser !== "undefined" ? browser : chrome;

const statusDot = document.getElementById("status-dot");
const searchInput = document.getElementById("search");
const resultsEl = document.getElementById("results");
const msgEl = document.getElementById("msg");

function send(type, extra = {}) {
  return api.runtime.sendMessage({ type, ...extra });
}

async function checkStatus() {
  const res = await send("STATUS");
  statusDot.className = res.ok ? "ok" : "bad";
  msgEl.textContent = res.ok
    ? `flatpak ${res.data.flatpak_version ?? "?"}`
    : `Daemon unavailable: ${res.error}`;
}

async function loadInstalled() {
  const res = await send("LIST");
  resultsEl.innerHTML = "";
  if (!res.ok) {
    msgEl.textContent = res.error;
    return;
  }
  for (const app of res.data) {
    resultsEl.appendChild(renderRow(app.name, app.app_id, "Uninstall", "UNINSTALL"));
  }
}

function renderRow(title, appId, actionLabel, actionType) {
  const li = document.createElement("li");
  const label = document.createElement("span");
  label.textContent = title;
  const btn = document.createElement("button");
  btn.textContent = actionLabel;
  btn.onclick = async () => {
    btn.disabled = true;
    btn.textContent = "...";
    const res = await send(actionType, { appId });
    msgEl.textContent = res.ok ? `Done: ${title}` : res.error;
    await loadInstalled();
  };
  li.appendChild(label);
  li.appendChild(btn);
  return li;
}

let searchTimeout;
searchInput.addEventListener("input", () => {
  clearTimeout(searchTimeout);
  const q = searchInput.value.trim();
  if (!q) {
    loadInstalled();
    return;
  }
  searchTimeout = setTimeout(async () => {
    const res = await send("SEARCH", { query: q });
    resultsEl.innerHTML = "";
    if (!res.ok) {
      msgEl.textContent = res.error;
      return;
    }
    const lines = res.data.split("\n").filter(Boolean).slice(1); // skip the table header
    for (const line of lines) {
      const [appId, name] = line.split("\t");
      if (!appId) continue;
      resultsEl.appendChild(renderRow(name || appId, appId, "Install", "INSTALL"));
    }
  }, 350);
});

checkStatus();
loadInstalled();
