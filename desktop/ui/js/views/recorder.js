import { api } from '../api.js';
import { button } from '../controls.js';
import { h, icon, show, text } from '../dom.js';
import { t } from '../i18n.js';

/** Records a test and plays it back. Every copy on screen shows the same recording, kept in app.test. */
export class Recorder {
  constructor(app, { title, help }) {
    this.app = app;
    this.help = help;
    this.button = button({ label: t('rec.start'), iconName: 'record', onclick: () => this.toggle() });
    this.button.setAttribute('aria-describedby', `${help}-text`);
    this.time = h('span', { class: 'num rec-time', hidden: true });
    this.helpText = h('p', { class: 'help', id: `${help}-text` });
    this.file = h('span', { class: 'rec-file' });
    this.play = button({ label: t('rec.play'), iconName: 'play', onclick: () => this.togglePlaying() });
    this.saved = h('div', { class: 'rec-saved', role: 'status' });
    this.savedRow = [this.file, h('div', { class: 'actions' }, this.play, button({
      label: t('rec.open'), iconName: 'folder', kind: 'quiet', onclick: () => app.run(() => api.openRecordings(), 'fail.folder'),
    }))];
    this.el = h('section', { class: 'group recorder' },
      h('div', { class: 'recorder-text' }, h('h2', {}, t(title)), this.helpText),
      h('div', { class: 'recorder-actions' }, this.button, this.time), this.saved);
  }

  destroy() {
    clearInterval(this.timer);
    this.stopPlaying();
  }

  /** Leaving the screen stops the sound. */
  leave() { this.stopPlaying(); }

  async toggle() {
    const { app } = this;
    if (app.test.busy) return;
    app.test.busy = true;
    this.stopPlaying();
    if (app.state.recording) {
      const [ok, path] = await app.run(() => api.stopRecording(), 'fail.record');
      if (ok && path) app.test.file = path.split(/[\\/]/).pop();
    } else {
      app.test.file = null;
      const [ok] = await app.run(() => api.startRecording(), 'fail.record');
      if (ok) app.test.since = performance.now();
    }
    app.test.busy = false;
    app.render();
  }

  // Only ever after a click, and through the speakers Windows has as default.
  async togglePlaying() {
    if (this.audio) { this.stopPlaying(); return; }
    const [ok, bytes] = await this.app.run(() => api.readRecording(),
      (code) => (code === 'recording_too_long' ? 'fail.play_long' : 'fail.play'));
    if (!ok || this.audio) return;
    const url = URL.createObjectURL(new Blob([bytes], { type: 'audio/wav' }));
    const audio = new Audio(url);
    this.audio = audio;
    this.url = url;
    audio.onended = () => this.stopPlaying();
    this.showPlaying();
    await this.app.run(() => audio.play(), 'fail.play').then(([started]) => { if (!started) this.stopPlaying(); });
  }

  stopPlaying() {
    if (!this.audio) return;
    this.audio.onended = null;
    this.audio.pause();
    this.audio = null;
    URL.revokeObjectURL(this.url);
    this.showPlaying();
  }

  showPlaying() {
    const playing = Boolean(this.audio);
    this.play.replaceChildren(icon(playing ? 'stop' : 'play'), h('span', {}, t(playing ? 'rec.play_stop' : 'rec.play')));
  }

  update(state) {
    const connected = state.status === 'connected';
    const { file } = this.app.test;
    // A muted phone sends nothing, so there would be nothing to record.
    this.button.disabled = !state.recording && (!connected || state.muted);
    text(this.helpText, t(!connected ? 'rec.offline' : state.muted ? 'rec.muted' : this.help));
    if (file !== this.shownFile) {
      this.shownFile = file;
      this.stopPlaying();
      if (file) text(this.file, t('rec.saved', { file }));
      this.saved.replaceChildren(...(file ? this.savedRow : []));
    }
    if (state.recording === this.wasRecording) return;
    this.wasRecording = state.recording;
    this.button.replaceChildren(icon(state.recording ? 'stop' : 'record'), h('span', {}, t(state.recording ? 'rec.stop' : 'rec.start')));
    clearInterval(this.timer);
    show(this.time, state.recording);
    if (!state.recording) return;
    this.app.test.since ??= performance.now();
    const tick = () => {
      const s = Math.max(0, Math.floor((performance.now() - this.app.test.since) / 1000));
      text(this.time, `${Math.floor(s / 60)}:${String(s % 60).padStart(2, '0')}`);
    };
    tick();
    this.timer = setInterval(tick, 500);
  }
}
