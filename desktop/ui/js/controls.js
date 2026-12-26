// Reusable controls. All of them are native inputs underneath.
import { h, icon } from './dom.js';

let serial = 0;
const uid = (name) => `${name}-${++serial}`;

export function button({ label, iconName, kind = 'plain', onclick, ...rest }) {
  return h('button', { type: 'button', class: `btn btn-${kind}`, onclick, ...rest },
    iconName && icon(iconName), h('span', {}, label));
}

/** On or off. Returns the row and a setter that does not fire onchange. */
export function toggle({ label, help, onchange }) {
  const id = uid('sw');
  const input = h('input', {
    type: 'checkbox', role: 'switch', id, class: 'switch',
    'aria-describedby': help ? `${id}-help` : null,
    onchange: () => onchange(input.checked),
  });
  const el = h('div', { class: 'row' },
    h('div', { class: 'row-text' },
      h('label', { for: id, class: 'row-label' }, label),
      help && h('p', { class: 'help', id: `${id}-help` }, help)),
    input);
  return { el, input, set: (value) => { input.checked = value; } };
}

/** One of a few. options: [{ value, label, help? }]. With help it is a list, without it a segmented bar. */
export function choice({ label, options, onchange, name = uid('ch'), hideLabel = false }) {
  const list = options.some((o) => o.help);
  const inputs = new Map();
  const el = h('fieldset', { class: list ? 'choice choice-list' : 'choice choice-bar' },
    h('legend', { class: hideLabel ? 'sr-only' : 'row-label' }, label),
    h('div', { class: 'choice-options' }, options.map(({ value, label: optionLabel, help }) => {
      const id = uid('op');
      const input = h('input', {
        type: 'radio', name, id, value, 'aria-describedby': help ? `${id}-help` : null,
        onchange: () => onchange(value),
      });
      inputs.set(value, input);
      return h('label', { class: 'choice-option', for: id }, input,
        h('span', { class: 'choice-text' }, h('span', { class: 'choice-label' }, optionLabel),
          help && h('span', { class: 'help', id: `${id}-help` }, help)));
    })));
  return { el, set: (value) => { const input = inputs.get(value); if (input) input.checked = true; } };
}

/** A slider that saves a moment after moving. The filled part starts at `origin`. */
export function slider({ label, help, min, max, step, origin, format, onchange }) {
  const id = uid('range');
  const value = h('output', { class: 'num', for: id });
  let timer = 0;
  const save = () => { clearTimeout(timer); timer = 0; onchange(input.valueAsNumber); };
  const input = h('input', {
    type: 'range', id, min: String(min), max: String(max), step: String(step), class: 'range',
    'aria-describedby': help ? `${id}-help` : null,
    oninput: () => { paint(); clearTimeout(timer); timer = setTimeout(save, 120); },
    onchange: save,
  });
  const paint = () => {
    const now = input.valueAsNumber;
    const at = (v) => (v - min) / (max - min);
    value.textContent = format(now);
    input.setAttribute('aria-valuetext', value.textContent);
    input.style.setProperty('--from', String(at(Math.min(now, origin))));
    input.style.setProperty('--to', String(at(Math.max(now, origin))));
  };
  const el = h('div', { class: 'slider' },
    h('div', { class: 'slider-head' }, h('label', { for: id, class: 'row-label' }, label), value),
    help && h('p', { class: 'help', id: `${id}-help` }, help), input);
  return {
    el,
    // Not while it is being moved, or it would fight the hand.
    set: (next) => { if (!timer) { input.value = String(next); paint(); } },
    destroy: () => clearTimeout(timer),
  };
}

let toastTimer;
export function toast(message, kind = 'info') {
  const box = document.getElementById('toast');
  if (!box) return;
  clearTimeout(toastTimer);
  box.replaceChildren(icon(kind === 'error' ? 'alert' : 'check'), h('span', {}, message));
  box.className = `toast toast-${kind} is-open`;
  toastTimer = setTimeout(() => { box.className = 'toast'; box.replaceChildren(); }, kind === 'error' ? 8000 : 4000);
}

/** Resolves to true when the user confirms. Escape and Cancel mean no. */
export function confirmDialog({ title, body, action, cancel }) {
  return new Promise((resolve) => {
    const titleId = uid('dlg');
    const yes = button({ label: action, kind: 'danger', onclick: () => dialog.close('yes') });
    const no = button({ label: cancel, onclick: () => dialog.close('no') });
    const dialog = h('dialog', { class: 'dialog', 'aria-labelledby': titleId },
      h('h2', { id: titleId }, title), h('p', {}, body), h('div', { class: 'actions actions-end' }, no, yes));
    dialog.addEventListener('close', () => { dialog.remove(); resolve(dialog.returnValue === 'yes'); });
    document.body.append(dialog);
    dialog.showModal();
    no.focus();
  });
}

