'use strict';

// Live board: EventSource sends new HTML for #live, and JS only moves things.
const reduced = () => matchMedia('(prefers-reduced-motion: reduce)').matches;
const fmt = s => `${Math.floor(s / 60)}m ${String(s % 60).padStart(2, '0')}s`;
const status = () => document.getElementById('status');
const KEY = 'conyard-theme';
const BUILD_KEY = 'conyard-build';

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
let loadedAt = Date.now();
let foldOpen = null;

function before() {
  const live = document.getElementById('live');
  const cards = new Map();
  const scrolls = new Map();
  const open = new Map();
  live.querySelectorAll('.card').forEach(c => {
    if (c.hidden) return;
    const col = c.closest('[data-column]');
    cards.set(c.dataset.id, {
      rect: c.getBoundingClientRect(),
      col: col && col.dataset.column,
      state: c.dataset.state
    });
  });
  live.querySelectorAll('.cards').forEach(el => {
    const col = el.closest('[data-column]');
    if (col) scrolls.set(col.dataset.column, el.scrollTop);
  });
  live.querySelectorAll('details').forEach(d => {
    const col = d.closest('[data-column]');
    if (col) open.set(col.dataset.column, d.open);
  });
  const active = document.activeElement;
  const fold = live.querySelector('details.worker-fold');
  if (fold) foldOpen = fold.open;
  let focus = null;
  if (active && live.contains(active)) {
    const card = active.closest('.card');
    focus = {
      id: card && card.dataset.id,
      cls: String(active.className || ''),
      fold: !!(fold && active === fold.querySelector('summary'))
    };
  }
  const board = live.querySelector('#board');
  const columnNames = live.querySelector('.column-nav');
  return { cards, scrolls, open, focus, boardLeft: board ? board.scrollLeft : 0,
    namesLeft: columnNames ? columnNames.scrollLeft : 0 };
}

function restore(old, live) {
  const board = live.querySelector('#board');
  if (board) board.scrollLeft = old.boardLeft;
  const columnNames = live.querySelector('.column-nav');
  if (columnNames) columnNames.scrollLeft = old.namesLeft;
  live.querySelectorAll('.cards').forEach(el => {
    const col = el.closest('[data-column]');
    const top = col && old.scrolls.get(col.dataset.column);
    if (top !== undefined) el.scrollTop = top;
  });
  live.querySelectorAll('details').forEach(d => {
    const col = d.closest('[data-column]');
    if (col && old.open.get(col.dataset.column)) d.open = true;
  });
  const fold = live.querySelector('details.worker-fold');
  if (fold && foldOpen !== null) fold.open = foldOpen;
  if (!old.focus) return;
  if (old.focus.fold) {
    const summary = fold && fold.querySelector('summary');
    if (summary) summary.focus({ preventScroll: true });
    return;
  }
  const host = old.focus.id && live.querySelector(`.card[data-id="${old.focus.id}"]`);
  const names = old.focus.cls.trim().split(/\s+/).filter(c => c && !c.startsWith('card--'));
  const inner = host && names.length && host.querySelector(names.map(c => `.${c}`).join(''));
  const target = inner || host;
  if (target && typeof target.focus === 'function') target.focus({ preventScroll: true });
}

function animate(old, live) {
  if (reduced()) return;
  live.querySelectorAll('.card').forEach(c => {
    const prev = old.cards.get(c.dataset.id);
    const now = c.getBoundingClientRect();
    if (!prev) {
      c.classList.add('card--new');
      setTimeout(() => c.classList.remove('card--new'), 300);
      return;
    }
    const col = c.closest('[data-column]');
    const dx = prev.rect.left - now.left;
    const dy = prev.rect.top - now.top;
    if (prev.col !== (col && col.dataset.column) || Math.abs(dx) > 1 || Math.abs(dy) > 1) {
      c.style.transform = `translate(${dx}px, ${dy}px)`;
      c.getBoundingClientRect();
      requestAnimationFrame(() => {
        c.style.transition = 'transform 450ms ease';
        c.style.transform = '';
      });
      setTimeout(() => {
        c.style.transition = '';
        c.style.transform = '';
      }, 470);
    }
  });
}

function highlight(old, live) {
  live.querySelectorAll('.card').forEach(c => {
    const prev = old.cards.get(c.dataset.id);
    if (prev && prev.state !== c.dataset.state) {
      c.classList.add('card--changed');
      setTimeout(() => c.classList.remove('card--changed'), 900);
    }
  });
}

// The server writes UTC; the reader gets the local time.
function paintTimes() {
  document.querySelectorAll('#live time[data-unix]').forEach(el => {
    const unix = Number(el.dataset.unix);
    if (Number.isFinite(unix)) {
      el.textContent = new Date(unix * 1000).toLocaleTimeString([], { hour: '2-digit', minute: '2-digit', hour12: false });
    }
  });
}

// The fragment after # stays in the browser: it never reaches the server.
function areaOfAddress() {
  const hash = location.hash.startsWith('#') ? location.hash.slice(1) : location.hash;
  const area = new URLSearchParams(hash).get('area');
  return area || null;
}

// The area name is always written with textContent, never parsed as HTML.
function applyArea() {
  const area = areaOfAddress();
  const line = document.getElementById('area-filter');
  const text = document.getElementById('area-filter-text');
  let hidden = 0;
  document.querySelectorAll('#live .card').forEach(c => {
    const hide = area !== null && c.dataset.area !== area;
    c.hidden = hide;
    if (hide) hidden++;
  });
  line.hidden = area === null;
  if (area !== null) text.textContent = `Only ${area}, ${hidden} hidden`;
}

function apply(html) {
  const tpl = document.createElement('template');
  tpl.innerHTML = html;
  if (shouldReload(pageBuild, buildValue(tpl.content), document.activeElement)) {
    location.reload();
    return;
  }
  closePreview();
  const live = document.getElementById('live');
  const old = before();
  live.replaceChildren(tpl.content);
  // restore must run after applyArea: hidden cards change how far a column can scroll.
  try {
    applyArea();
    paintTimes();
  } finally {
    restore(old, live);
  }
  animate(old, live);
  highlight(old, live);
  loadedAt = Date.now();
}

// Hover preview: copied from the card's hidden element with textContent only.
const touch = () => matchMedia('(hover: none), (pointer: coarse)').matches;
let pop = null, timer = null, hovered = null;

function closePreview() {
  clearTimeout(timer);
  timer = null;
  hovered = null;
  if (pop) pop.hidden = true;
}

function showPreview(card) {
  if (touch()) return;
  const src = card.querySelector('.preview');
  if (!src) return;
  if (!pop) {
    pop = document.createElement('div');
    pop.className = 'preview-pop';
    pop.id = 'preview-pop';
    pop.setAttribute('role', 'tooltip');
    pop.hidden = true;
    document.body.append(pop);
  }
  pop.replaceChildren();
  src.querySelectorAll('.preview-row').forEach(row => {
    const line = document.createElement('div');
    line.className = 'pop-row';
    const key = document.createElement('b');
    key.textContent = `${row.dataset.field}: `;
    line.append(key, document.createTextNode(row.textContent || ''));
    pop.append(line);
  });
  pop.hidden = false;
  const r = card.getBoundingClientRect();
  const w = pop.offsetWidth, h = pop.offsetHeight, pad = 8;
  let left = r.right + 10;
  if (left + w > innerWidth - pad) left = r.left - 10 - w;
  left = Math.max(pad, Math.min(left, innerWidth - w - pad));
  pop.style.left = `${left}px`;
  pop.style.top = `${Math.max(pad, Math.min(r.top, innerHeight - h - pad))}px`;
  hovered = card;
}

function previews() {
  const live = document.getElementById('live');
  const cardOf = e => e.target instanceof Element ? e.target.closest('.card') : null;
  live.addEventListener('mouseover', e => {
    const card = cardOf(e);
    if (!card || touch() || card === hovered) return;
    clearTimeout(timer);
    hovered = null;
    timer = setTimeout(() => showPreview(card), 400);
  });
  live.addEventListener('mouseout', e => {
    const card = cardOf(e);
    if (card && !card.contains(e.relatedTarget)) closePreview();
  });
  live.addEventListener('focusin', e => {
    const card = cardOf(e);
    if (card) { clearTimeout(timer); showPreview(card); }
  });
  live.addEventListener('focusout', e => {
    const card = cardOf(e);
    if (card && !card.contains(e.relatedTarget)) closePreview();
  });
  addEventListener('keydown', e => { if (e.key === 'Escape') closePreview(); });
  addEventListener('scroll', closePreview, true);
  addEventListener('resize', closePreview);
}

function tick() {
  const passed = Math.floor((Date.now() - loadedAt) / 1000);
  document.querySelectorAll('#live [data-seconds]').forEach(el => {
    const base = Number(el.dataset.seconds);
    if (Number.isFinite(base)) el.textContent = fmt(base + passed);
  });
}

function connect() {
  const es = new EventSource('/events');
  es.onopen = () => {
    status().textContent = 'Live';
    status().classList.remove('offline');
  };
  es.onmessage = e => {
    try { apply(JSON.parse(e.data)); } catch (_) { /* keep the last board */ }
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

function savedTheme() {
  try { return localStorage.getItem(KEY); } catch (_) { return null; }
}

const saved = savedTheme();
setTheme(saved ? saved === 'dark' : matchMedia('(prefers-color-scheme: dark)').matches);
document.getElementById('theme').addEventListener('click', () => {
  const dark = document.documentElement.dataset.theme !== 'dark';
  setTheme(dark);
  try { localStorage.setItem(KEY, dark ? 'dark' : 'light'); } catch (_) { /* private mode */ }
});

document.getElementById('area-filter-clear').addEventListener('click', e => {
  e.preventDefault();
  history.pushState(null, '', location.pathname + location.search);
  applyArea();
});
addEventListener('hashchange', applyArea);
addEventListener('popstate', applyArea);

paintTimes();
applyArea();
previews();
connect();
setInterval(tick, 1000);
