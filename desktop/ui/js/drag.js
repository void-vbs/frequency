// Moving the window by any empty part of it, for desktops that give it no title bar.

import { api } from './api.js';

const CONTROLS = 'a, button, input, select, textarea, label, summary';
const SLACK_PX = 4; // a click with an unsteady hand is not a drag

function isEmpty(event) {
  const { target } = event;
  if (!(target instanceof Element) || target.closest(CONTROLS)) return false;
  // Past this is the scroll bar.
  if (event.clientX >= document.documentElement.clientWidth) return false;
  const style = getComputedStyle(target);
  return style.cursor !== 'pointer' && style.userSelect !== 'text' && style.webkitUserSelect !== 'text';
}

/** `allowed` says whether the window can be moved right now. */
export function moveByDragging(allowed) {
  let from = null;
  document.addEventListener('mousedown', (event) => {
    from = event.button === 0 && allowed() && isEmpty(event) ? { x: event.clientX, y: event.clientY } : null;
  });
  document.addEventListener('mouseup', () => { from = null; });
  document.addEventListener('mousemove', (event) => {
    if (!from) return;
    if (!(event.buttons & 1)) { from = null; return; }
    if (Math.hypot(event.clientX - from.x, event.clientY - from.y) < SLACK_PX) return;
    from = null; // the desktop moves it from here on
    api.moveWindow().catch(console.error);
  });
}
