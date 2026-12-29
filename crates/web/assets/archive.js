'use strict';

// The archive is a plain page: only the theme and the wording of the days need JS.
const KEY = 'conyard-theme';

function setTheme(dark) {
  document.documentElement.dataset.theme = dark ? 'dark' : 'light';
  document.getElementById('theme').setAttribute('aria-label', dark ? 'Switch to light theme' : 'Switch to dark theme');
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

// Days are grouped in UTC, so they are named in UTC too.
document.querySelectorAll('.archive-day time[data-unix]').forEach(el => {
  const unix = Number(el.dataset.unix);
  if (!Number.isFinite(unix)) return;
  el.textContent = new Date(unix * 1000).toLocaleDateString([], {
    timeZone: 'UTC', weekday: 'short', year: 'numeric', month: 'short', day: 'numeric'
  });
});
