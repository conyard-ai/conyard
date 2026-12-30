'use strict';

// Task panel: filter and order the log locally, live update #live-story from SSE.
// JS only moves things; all untrusted text is escaped by Askama.
const status = () => document.getElementById('status');
const story = () => document.getElementById('live-story');
const KEY = 'conyard-theme';
const BUILD_KEY = 'conyard-build-panel';

// A new build reloads the page once, unless the reader is typing.
function shouldReload(now, incoming, active) {
  if (!now || !incoming || now === incoming) return false;
  if (active && ['INPUT', 'TEXTAREA', 'SELECT'].includes(active.tagName)) return false;
  // Without a memory it could reload for ever, so then it never does.
  try {
    if (sessionStorage.getItem(BUILD_KEY) === incoming) return false;
    sessionStorage.setItem(BUILD_KEY, incoming);
  } catch (_) { return false; }
  return true;
}

function buildValue(root) {
  const tag = root.querySelector('#build');
  return tag && tag.dataset.build ? tag.dataset.build : null;
}

// The version of the styles and the script of this page. Updates bring newer HTML, so it
// is read only once.
const pageBuild = buildValue(document);

// The contract's key carries the state, so a stopped task's closed contract is
// not reopened by a live update from a state where it was open.
function detailKey(d) {
  return d.dataset.details || d.querySelector('summary').textContent.trim();
}

function openDetails(host) {
  const keys = new Set();
  host.querySelectorAll('details').forEach(d => {
    if (d.open) keys.add(detailKey(d));
  });
  return keys;
}

// Clock times: the server sends UTC text with unix seconds in data-unix,
// so the page makes sense without JS; here the text becomes local time,
// with the date in front when the day is not today.
function paintTimes() {
  const today = new Date().toDateString();
  document.querySelectorAll('time[data-unix]').forEach(el => {
    const unix = Number(el.dataset.unix);
    if (!Number.isFinite(unix)) return;
    const d = new Date(unix * 1000);
    const clock = d.toLocaleTimeString([], { hour12: false });
    el.textContent = d.toDateString() === today
      ? clock
      : `${d.toLocaleDateString([], { month: 'short', day: 'numeric' })} ${clock}`;
  });
}

function apply(html) {
  const tpl = document.createElement('template');
  tpl.innerHTML = html;
  if (shouldReload(pageBuild, buildValue(tpl.content), document.activeElement)) {
    location.reload();
    return;
  }
  const host = story();
  const oldOpen = openDetails(host);
  const top = host.scrollTop;
  const pageY = scrollY;
  const tpl = document.createElement('template');
  tpl.innerHTML = html;
  host.replaceChildren(tpl.content);
  host.querySelectorAll('details').forEach(d => {
    if (oldOpen.has(detailKey(d))) d.open = true;
  });
  host.scrollTop = top;
  scrollTo(0, pageY);
  paintTimes();
  filterLog();
  orderLog();
}

const KINDS = { all: null, step: 'step', check: 'check', decision: 'decision' };

function filterLog() {
  const want = KINDS[document.getElementById('log-filter').value];
  document.querySelectorAll('#log > li').forEach(li => {
    li.hidden = want !== null && li.dataset.kind !== want;
  });
}

let newest = false;

function orderLog() {
  const log = document.getElementById('log');
  if (!log) return;
  const rows = Array.from(log.children);
  rows.sort((a, b) => newest
    ? Number(b.dataset.at) - Number(a.dataset.at)
    : Number(a.dataset.at) - Number(b.dataset.at));
  rows.forEach(r => log.append(r));
}

function connect() {
  const address = story().dataset.events;
  if (!address) return;
  const es = new EventSource(address);
  es.onopen = () => {
    status().textContent = 'Live';
    status().classList.remove('offline');
  };
  es.onmessage = e => {
    try { apply(JSON.parse(e.data)); } catch (_) { /* keep the last story */ }
  };
  es.onerror = () => {
    status().textContent = 'Not connected, trying again';
    status().classList.add('offline');
  };
}

function setTheme(dark) {
  document.documentElement.dataset.theme = dark ? 'dark' : 'light';
  const btn = document.getElementById('theme');
  btn.setAttribute('aria-label', dark ? 'Switch to light theme' : 'Switch to dark theme');
  document.getElementById('theme-text').textContent = dark ? 'Light' : 'Dark';
}

const saved = (() => {
  try { return localStorage.getItem(KEY); } catch (_) { return null; }
})();
setTheme(saved ? saved === 'dark' : matchMedia('(prefers-color-scheme: dark)').matches);
document.getElementById('theme').addEventListener('click', () => {
  const dark = document.documentElement.dataset.theme !== 'dark';
  setTheme(dark);
  try { localStorage.setItem(KEY, dark ? 'dark' : 'light'); } catch (_) { /* private mode */ }
});

document.getElementById('log-filter').addEventListener('change', filterLog);
document.getElementById('log-order').addEventListener('click', () => {
  newest = !newest;
  const btn = document.getElementById('log-order');
  btn.textContent = newest ? 'Oldest first' : 'Newest first';
  btn.setAttribute('aria-label', newest ? 'Show oldest entries first' : 'Show newest entries first');
  orderLog();
});
paintTimes();
filterLog();
orderLog();
connect();
