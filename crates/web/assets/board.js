'use strict';

// Live board: EventSource sends new HTML for #live, and JS only moves things.
const reduced = () => matchMedia('(prefers-reduced-motion: reduce)').matches;
const fmt = s => `${Math.floor(s / 60)}m ${String(s % 60).padStart(2, '0')}s`;
const status = () => document.getElementById('status');
const KEY = 'conyard-theme';

let loadedAt = Date.now();

function before() {
  const live = document.getElementById('live');
  const cards = new Map();
  const scrolls = new Map();
  live.querySelectorAll('.card').forEach(c => {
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
  const active = document.activeElement;
  let focus = null;
  if (active && live.contains(active)) {
    const card = active.closest('.card');
    focus = { id: card && card.dataset.id, cls: String(active.className || '') };
  }
  return { cards, scrolls, focus };
}

function restore(old, live) {
  live.querySelectorAll('.cards').forEach(el => {
    const col = el.closest('[data-column]');
    const top = col && old.scrolls.get(col.dataset.column);
    if (top !== undefined) el.scrollTop = top;
  });
  if (!old.focus) return;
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

function apply(html) {
  const live = document.getElementById('live');
  const old = before();
  const tpl = document.createElement('template');
  tpl.innerHTML = html;
  live.replaceChildren(tpl.content);
  restore(old, live);
  animate(old, live);
  highlight(old, live);
  loadedAt = Date.now();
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

connect();
setInterval(tick, 1000);
