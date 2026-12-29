# Conyard brand

An open hexagon: a "C" and a yard with one gate. Only proven work, the check mark, leaves it.

| File | Use |
|---|---|
| `logo-light.svg`, `logo-dark.svg` | Full logo on light or dark backgrounds |
| `mark-light.svg`, `mark-dark.svg` | Symbol alone, for headers and small spaces |
| `mark-mono.svg` | One colour, takes the colour of the text around it when inlined |
| `icon.svg`, `icon-*.png`, `favicon.ico` | App icon, browser tab, home screen |
| `social.svg`, `social.png` | Link preview, 1280 x 640 |

| Colour | Value |
|---|---|
| Ink | `#0F172A` |
| Paper | `#F8FAFC` |
| Amber | `#F59E0B` |
| Night | `#0B1220` |

These four colours become CSS custom properties in `crates/web/assets/tokens.css`: `--ink`, `--paper`, `--amber` and `--night`. `:root` is the light theme and `[data-theme="dark"]` is the dark one; both declare the same tokens. Amber marks active or needs-you items and is never used as text: `--amber-text` carries amber words so every text and background pair reaches at least 4.5:1 contrast, which `tests/ui_tokens.rs` checks.

Keep free space around the logo of at least a quarter of its height. Do not stretch it, recolour it or put it on a busy picture.
