// The live wave is a radio dial: ticks on a centre line and one needle.
// The rules (geometry, timing, colours) come from design/BRAND.md.

const PITCH = 9;
const TICK = 3;
const REST = 8;
const REST_TALL = 16;
const STEP_MS = 33;
const FALL_PER_STEP = STEP_MS / 180;
const CLIP_STEPS = Math.round(600 / STEP_MS);
const LOCK_MS = 700;
const KNOB_RADIUS = 66; // the mute button plus a little air

const toLevel = (db) => Math.min(1, Math.max(0, (db + 54) / 54));

// Overshoots a little, like a needle that finds its station.
const spring = (t) => 1 - Math.exp(-6 * t) * Math.cos(9 * t);

export class Dial {
  /** mode: 'waiting' | 'connecting' | 'live' | 'muted' */
  constructor(canvas) {
    this.canvas = canvas;
    this.ctx = canvas.getContext('2d');
    this.mode = 'waiting';
    this.target = 0;
    this.level = 0;
    this.clip = false;
    this.history = [];
    this.needle = 0; // offset from the centre, -1..1
    this.phase = 0;
    this.onScreen = false;
    this.frame = 0;
    this.last = 0;
    this.motion = matchMedia('(prefers-reduced-motion: reduce)');
    this.dark = matchMedia('(prefers-color-scheme: dark)');

    this.redraw = () => { this.readColours(); this.draw(); this.wake(); };
    this.wake = this.wake.bind(this);
    this.tick = this.tick.bind(this);
    this.resizer = new ResizeObserver(() => { this.resize(); this.draw(); });
    this.watcher = new IntersectionObserver(([entry]) => { this.onScreen = entry.isIntersecting; this.wake(); });
    this.resizer.observe(canvas);
    this.watcher.observe(canvas);
    document.addEventListener('visibilitychange', this.wake);
    this.motion.addEventListener('change', this.redraw);
    this.dark.addEventListener('change', this.redraw);
    this.readColours();
  }

  destroy() {
    cancelAnimationFrame(this.frame);
    this.frame = 0;
    this.onScreen = false;
    this.resizer.disconnect();
    this.watcher.disconnect();
    document.removeEventListener('visibilitychange', this.wake);
    this.motion.removeEventListener('change', this.redraw);
    this.dark.removeEventListener('change', this.redraw);
  }

  readColours() {
    const style = getComputedStyle(document.documentElement);
    const token = (name) => style.getPropertyValue(`--${name}`).trim();
    this.colour = {
      wave1: token('wave-1'), wave2: token('wave-2'), wave3: token('wave-3'),
      idle: token('wave-idle'), muted: token('wave-muted'), clip: token('wave-clip'), needle: token('accent-ink'),
    };
  }

  resize() {
    const { width, height } = this.canvas.getBoundingClientRect();
    const ratio = window.devicePixelRatio || 1;
    this.width = width;
    this.height = height;
    this.canvas.width = Math.round(width * ratio);
    this.canvas.height = Math.round(height * ratio);
    this.ctx.setTransform(ratio, 0, 0, ratio, 0, 0);
  }

  setMode(mode) {
    if (mode === this.mode) return;
    const wasSearching = this.searching();
    this.mode = mode;
    if (wasSearching && !this.searching()) {
      this.lockFrom = this.motion.matches ? 0 : this.needle;
      this.lockAt = performance.now();
    }
    if (mode !== 'live') { this.target = 0; this.level = 0; this.clip = false; }
    if (this.searching()) this.history = [];
    this.wake();
  }

  searching() { return this.mode === 'waiting' || this.mode === 'connecting'; }

  push({ peak_db, clipping }) {
    if (this.mode !== 'live') return;
    this.target = toLevel(peak_db);
    if (this.target > this.level) this.level = this.target;
    if (clipping) this.clip = true;
    this.wake();
  }

  wake() {
    if (this.frame || !this.onScreen || document.hidden) return;
    this.last = 0;
    this.frame = requestAnimationFrame(this.tick);
  }

  tick(now) {
    this.frame = 0;
    if (!this.onScreen || document.hidden) return;
    const elapsed = this.last ? now - this.last : STEP_MS;
    if (elapsed >= STEP_MS - 2) {
      this.last = now;
      // After a pause the dial goes on from here instead of catching up.
      this.advance(now, Math.min(elapsed, STEP_MS * 3));
      this.draw();
    }
    if (this.busy(now)) this.frame = requestAnimationFrame(this.tick);
  }

  busy(now) {
    if (this.searching()) return !this.motion.matches;
    if (this.lockAt && now - this.lockAt < LOCK_MS) return true;
    if (this.mode === 'live') return this.target > 0 || this.level > 0 || this.history.some((h) => h.level > 0.002);
    return this.history.some((h) => h.level > 0.002);
  }

  advance(now, elapsed) {
    if (this.searching()) {
      if (this.motion.matches) { this.needle = 0; return; }
      const sweep = this.mode === 'waiting' ? 6000 : 1600;
      this.phase += elapsed / sweep;
      this.needle = Math.sin(this.phase * Math.PI) * (this.mode === 'waiting' ? 1 : 0.33);
      return;
    }
    if (this.lockAt) {
      const t = (now - this.lockAt) / LOCK_MS;
      this.needle = t >= 1 ? 0 : this.lockFrom * (1 - spring(t));
      if (t >= 1) this.lockAt = 0;
    }
    if (this.mode === 'muted') {
      for (const h of this.history) h.level = Math.max(0, h.level - FALL_PER_STEP);
      return;
    }
    this.level = Math.max(this.target, this.level - FALL_PER_STEP);
    this.history.unshift({ level: this.level, clip: this.clip });
    this.clip = false;
    this.history.length = Math.min(this.history.length, Math.ceil(this.width / PITCH / 2) + 1);
  }

  draw() {
    const { ctx, width, height, colour } = this;
    if (!width) return;
    ctx.clearRect(0, 0, width, height);
    const centre = width / 2;
    const middle = height / 2;
    const count = Math.ceil(centre / PITCH);
    const hidden = this.searching() ? 0 : Math.ceil(KNOB_RADIUS / PITCH); // ticks behind the knob
    const needleX = centre + this.needle * (centre - 32);
    const still = this.motion.matches;
    const searching = this.searching();
    ctx.lineCap = 'round';
    ctx.lineWidth = TICK;

    for (let i = -count; i <= count; i++) {
      const n = Math.abs(i);
      if (n < hidden) continue;
      const x = centre + i * PITCH;
      let size = n % 5 === 0 ? REST_TALL : REST;
      let stroke = colour.idle;
      if (searching) {
        const near = Math.abs(x - needleX) / PITCH;
        if (near < 2.5) size += 12 * (1 - near / 2.5);
      } else {
        const step = n - hidden;
        const steps = count - hidden + 1;
        const entry = this.history[still ? 0 : step];
        const level = entry?.level ?? 0;
        size += level * Math.pow(Math.max(0, 1 - step / steps), 0.6) * (height * 0.8 - REST_TALL);
        if (this.mode === 'muted') stroke = colour.muted;
        else if (entry?.clip && (still || step < CLIP_STEPS)) stroke = step % 2 ? colour.wave1 : colour.clip; // dark ones between, so the red stands out
        else stroke = step < steps / 3 ? colour.wave1 : step < steps * 0.85 ? colour.wave2 : colour.wave3;
      }
      const half = Math.max(0, (size - TICK) / 2);
      ctx.strokeStyle = stroke;
      ctx.beginPath();
      ctx.moveTo(x, middle - half);
      ctx.lineTo(x, middle + half);
      ctx.stroke();
    }

    ctx.strokeStyle = searching ? colour.needle : this.mode === 'muted' ? colour.muted : colour.wave1;
    ctx.lineWidth = 4;
    ctx.beginPath();
    ctx.moveTo(needleX, 2);
    ctx.lineTo(needleX, height - 2);
    ctx.stroke();
  }
}
