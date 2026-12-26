// Checks tokens.json: WCAG contrast of every pair in use, and that tokens.css has the same colours.
import { readFileSync } from "node:fs";
const at = (f) => readFileSync(new URL(f, import.meta.url), "utf8");
const { color } = JSON.parse(at("tokens.json"));
const lum = (h) => {
  const c = [1, 3, 5].map((i) => parseInt(h.slice(i, i + 2), 16) / 255)
    .map((v) => (v <= 0.04045 ? v / 12.92 : ((v + 0.055) / 1.055) ** 2.4));
  return 0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2];
};
const ratio = (a, b) => { const [x, y] = [lum(a), lum(b)].sort((p, q) => q - p); return (x + 0.05) / (y + 0.05); };
const pairs = [];
for (const s of ["bg", "surface", "surface-raised", "surface-sunken"]) {
  for (const f of ["text", "text-muted", "accent-ink", "live-ink", "muted-ink", "ok", "warn", "danger"]) pairs.push([f, s, 4.5]);
  for (const f of ["line-strong", "wave-idle", "focus"]) pairs.push([f, s, 3]);
}
for (const s of ["accent", "accent-hover", "accent-press"]) pairs.push(["accent-text", s, 4.5]);
pairs.push(["live-text", "live", 4.5], ["muted-text", "muted", 4.5], ["danger-text", "danger", 4.5],
  ["wave-1", "live", 3], ["wave-2", "live", 3], ["wave-clip", "live", 3], ["wave-muted", "muted", 3]);
let bad = 0;
for (const [theme, c] of Object.entries(color))
  for (const [f, b, min] of pairs) {
    const r = ratio(c[f], c[b]);
    if (r < min) bad++;
    if (r < min || process.argv.includes("-v")) console.log(r < min ? "FAIL" : "ok  ", theme, f, "on", b, r.toFixed(2), "min", min);
  }
const css = at("tokens.css");
const block = (start) => { const i = css.indexOf(start); return i < 0 ? "" : css.slice(i, css.indexOf("}", i)); };
const blocks = { light: [":root {"], dark: [':root:not([data-theme="light"]) {', ':root[data-theme="dark"] {'] };
for (const [theme, starts] of Object.entries(blocks))
  for (const s of starts)
    for (const [k, v] of Object.entries(color[theme]))
      if (!block(s).includes(`--${k}: ${v};`)) { bad++; console.log("CSS differs:", s, k, v); }
console.log(bad ? `${bad} problems` : "All tokens pass");
process.exit(bad ? 1 : 0);
