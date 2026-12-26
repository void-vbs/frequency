import { api } from '../api.js';
import { button, confirmDialog, slider, toast } from '../controls.js';
import { h, icon, show, text } from '../dom.js';
import { number, percent, t } from '../i18n.js';
import { AI_VOICES, PLAIN, VOICES, aiFails, isAi, voiceOf } from '../voices.js';
import { Recorder } from './recorder.js';

const signed = (value) => `${value > 0 ? '+' : value < 0 ? '\u2212' : ''}${number(Math.abs(value))}`;

export class VoicesView {
  constructor(app) {
    this.app = app;
    this.title = h('h1', { tabindex: '-1' }, t('voices.title'));
    this.inputs = new Map();
    const group = (voices, legend, hidden, ...more) => h('fieldset', { class: 'voices' },
      h('legend', { class: hidden ? 'sr-only' : 'voices-legend' }, legend), ...more,
      h('div', { class: 'voice-grid' }, voices.map((voice) => this.card(voice))));
    this.effects = group(VOICES, t('voices.title'), true);
    this.ai = group(AI_VOICES, t('ai.title'), false, this.buildAi());

    const knob = (key, range) => slider({
      label: t(`voices.${key}`), help: t(`voices.${key}_help`), ...range,
      onchange: (value) => { if (value !== app.state.settings[`voice_${key}`]) app.saveSettings({ [`voice_${key}`]: value }); },
    });
    this.intensity = knob('intensity', { min: 0, max: 100, step: 5, origin: 0, format: percent });
    this.pitch = knob('pitch', { min: -12, max: 12, step: 1, origin: 0, format: (v) => t('voices.semitones', { value: signed(v) }) });
    this.formant = knob('formant', { min: -6, max: 6, step: 1, origin: 0, format: signed });
    this.reset = h('button', {
      type: 'button', class: 'icon-btn', 'aria-label': t('voices.reset'), title: t('voices.reset'),
      onclick: () => { app.saveSettings({ ...PLAIN }); this.current.focus(); },
    }, icon('refresh'));
    this.current = h('h2', { tabindex: '-1' });
    this.about = h('p', { class: 'help' });
    this.controls = h('div', { class: 'voice-controls' }, this.intensity.el, this.pitch.el, this.formant.el);
    this.recorder = new Recorder(app, { title: 'rec.title_voice', help: 'rec.help_voice' });

    this.el = h('div', { class: 'voices-view', hidden: true },
      h('div', { class: 'voices-head' }, this.title, h('p', { class: 'help' }, t('voices.intro'))),
      h('div', { class: 'voices-main' }, this.effects, this.ai),
      h('div', { class: 'voices-side' },
        h('section', { class: 'group' },
          h('div', { class: 'voice-current' }, h('div', { class: 'grow' }, this.current, this.about), this.reset),
          this.controls),
        this.recorder.el));
  }

  destroy() {
    for (const control of [this.intensity, this.pitch, this.formant]) control.destroy();
    this.recorder.destroy();
  }

  leave() { this.recorder.leave(); }

  focus() { this.title.focus({ preventScroll: true }); }

  /** Where the AI voices are downloaded and removed. */
  buildAi() {
    const { app } = this;
    this.aiHelp = h('p', { class: 'help', id: 'ai-help' });
    this.aiGet = button({
      label: t('ai.download'), iconName: 'download', 'aria-describedby': 'ai-help',
      onclick: async () => {
        const [ok] = await app.run(() => api.downloadVoices(), (code) => (code === 'download_cancelled' ? null : `fail.${code}`));
        if (ok) toast(t('ai.done'));
      },
    });
    this.aiRemove = button({
      label: t('ai.remove'), iconName: 'trash', kind: 'quiet',
      onclick: async () => {
        const yes = await confirmDialog({ title: t('ai.remove_title'), body: t('ai.remove_body'), action: t('ai.remove'), cancel: t('action.cancel') });
        if (yes) await app.run(() => api.removeVoices(), 'fail.save');
      },
    });
    this.aiBar = h('progress', { max: '100', 'aria-label': t('ai.downloading') });
    this.aiPercent = h('span', { class: 'num' });
    this.aiBusy = h('div', { class: 'ai-busy' }, this.aiBar, this.aiPercent,
      button({ label: t('action.cancel'), kind: 'quiet', onclick: () => app.run(() => api.cancelVoices()) }));
    return h('div', { class: 'ai-get' }, this.aiHelp, this.aiGet, this.aiBusy, this.aiRemove);
  }

  updateAi({ ai, settings }) {
    text(this.aiHelp, t(ai.status === 'unsupported' ? 'ai.unsupported' : ai.status === 'ready' ? 'ai.help_ready' : 'ai.help'));
    show(this.aiGet, ai.status === 'missing');
    show(this.aiBusy, ai.status === 'downloading');
    show(this.aiRemove, ai.status === 'ready');
    this.aiBar.value = ai.progress;
    text(this.aiPercent, percent(ai.progress));
    for (const { id } of AI_VOICES) this.inputs.get(id).disabled = ai.status !== 'ready' && settings.voice !== id;
  }

  card({ id, icon: name }) {
    const input = h('input', {
      type: 'radio', name: 'voice', value: id, class: 'sr-only', 'aria-describedby': `voice-${id}-help`,
      // Each voice starts as it was designed.
      onchange: () => this.app.saveSettings({ voice: id, ...PLAIN }),
    });
    this.inputs.set(id, input);
    return h('label', { class: 'voice-card' }, input, icon(name),
      h('span', { class: 'voice-text' }, h('span', { class: 'voice-name' }, t(`voice.${id}`)),
        h('span', { class: 'help', id: `voice-${id}-help` }, t(`voice.${id}_help`))));
  }

  update(state) {
    const { settings } = state;
    const { id } = voiceOf(settings);
    this.inputs.get(id).checked = true;
    text(this.current, t(`voice.${id}`));
    this.updateAi(state);
    text(this.about, t(id === 'natural' ? 'voices.off'
      : !aiFails(state) ? 'voices.adjust' : state.ai.too_slow ? 'ai.too_slow' : 'ai.absent'));
    show(this.controls, id !== 'natural');
    show(this.intensity.el, !isAi(id)); // the network converts everything or nothing
    this.intensity.set(settings.voice_intensity);
    this.pitch.set(settings.voice_pitch);
    this.formant.set(settings.voice_formant);
    const changed = Object.entries(PLAIN).some(([key, value]) => settings[key] !== value);
    show(this.reset, id !== 'natural' && changed);
    this.recorder.update(state);
  }
}
