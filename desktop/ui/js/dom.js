// Small DOM helpers. Text is always set as text, never as markup.

const SVG = 'http://www.w3.org/2000/svg';

/** h('button', { class: 'btn', onclick: fn, 'aria-label': 'x' }, 'text', node) */
export function h(tag, props = {}, ...children) {
  const el = document.createElement(tag);
  for (const [key, value] of Object.entries(props)) {
    if (value === undefined || value === null || value === false) continue;
    if (key.startsWith('on')) el.addEventListener(key.slice(2), value);
    else if (key in el && typeof value !== 'string') el[key] = value;
    else el.setAttribute(key, value === true ? '' : value);
  }
  el.append(...children.flat().filter((c) => c !== null && c !== undefined && c !== false));
  return el;
}

/** Decorative icon from the sprite. The control around it carries the label. */
export function icon(name, cls = '') {
  const svg = document.createElementNS(SVG, 'svg');
  svg.setAttribute('class', `icon ${cls}`.trim());
  svg.setAttribute('aria-hidden', 'true');
  svg.setAttribute('focusable', 'false');
  const use = document.createElementNS(SVG, 'use');
  use.setAttribute('href', `assets/icons.svg#${name}`);
  svg.append(use);
  return svg;
}

export function setIcon(svg, name) {
  const use = svg.firstElementChild;
  const href = `assets/icons.svg#${name}`;
  if (use.getAttribute('href') !== href) use.setAttribute('href', href);
}

/** Writes only when the text changed, so live regions stay quiet. */
export function text(el, value) {
  if (el.textContent !== value) el.textContent = value;
}

/** Like text(), with the {value} part in the narrow type for figures. */
export function figure(el, sentence, value) {
  const full = sentence.replace('{value}', value);
  if (el.textContent === full) return;
  const [before, after] = sentence.split('{value}');
  el.replaceChildren(before, h('span', { class: 'num' }, value), after ?? '');
}

export function show(el, visible) {
  // SVG elements have no `hidden` property, only the attribute.
  if (el.hasAttribute('hidden') === Boolean(visible)) el.toggleAttribute('hidden', !visible);
}
