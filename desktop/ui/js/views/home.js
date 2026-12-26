import { api } from '../api.js';
import { button, choice, toggle } from '../controls.js';
import { figure, h, icon, setIcon, show, text } from '../dom.js';
import { number, percent, t } from '../i18n.js';
import { CABLE_URL, ISSUES_URL } from '../links.js';
import { Dial } from '../wave.js';

const PROBLEMS = {
  port_in_use: { icon: 'wifi-off' },
  device_lost: { icon: 'link-off', action: 'device_lost.action', choose: true },
  audio_failed: { icon: 'alert', choose: true },
  internal: { icon: 'alert', report: true },
};

export class HomeView {
  constructor(app) {
    this.app = app;
    this.buildHero();
    this.buildProblem();
    this.side = h('div', { class: 'home-side' }, this.buildSound(), this.buildQuality(), this.buildUse());
    this.el = h('div', { class: 'home', hidden: true },
      h('div', { class: 'home-main' }, this.hero, this.problem, this.buildRecorder()), this.side);
    this.recent = [];
    this.listener = setInterval(() => this.judgeLevel(), 500);
  }

  destroy() {
    clearInterval(this.listener);
    clearInterval(this.recTimer);
    clearTimeout(this.gainTimer);
    this.dial.destroy();
  }

  focus() { (this.hero.hidden ? this.problemTitle : this.title).focus({ preventScroll: true }); }

  themeChanged() { this.dial.redraw(); }

  // --- The dial -----------------------------------------------------------

  buildHero() {
    this.title = h('h1', { tabindex: '-1' });
    this.subIcon = icon('alert');
    this.subText = h('span');
    this.sub = h('p', { class: 'hero-sub' }, this.subIcon, this.subText);
    this.canvas = h('canvas', { 'aria-hidden': 'true' });
    this.muteIcon = icon('mic');
    this.muteText = h('span');
    this.mute = h('button', {
      type: 'button', class: 'knob', 'aria-keyshortcuts': 'M', title: t('mute.key'),
      onclick: () => this.app.setMuted(!this.app.state.muted),
    }, this.muteIcon, this.muteText);
    this.phoneName = h('span', { class: 'phone-name' });
    this.batteryIcon = icon('battery');
    this.batteryText = h('span');
    this.battery = h('span', { class: 'battery' }, this.batteryIcon, this.batteryText);
    this.leaveButton = button({ label: t('phone.disconnect'), kind: 'on-panel', onclick: () => this.app.disconnect() });
    this.pairButton = button({ label: t('phone.pair_other'), iconName: 'qr', onclick: () => this.app.go('pair') });
    this.phoneRow = h('div', { class: 'phone' }, icon('phone'),
      h('span', { class: 'phone-text' }, this.phoneName, this.battery), this.leaveButton);
    this.hero = h('section', { class: 'hero' },
      h('div', { class: 'hero-text', 'aria-live': 'polite' }, this.title, this.sub),
      h('div', { class: 'hero-dial' }, this.canvas, this.mute),
      h('div', { class: 'hero-foot' }, this.phoneRow, this.pairButton));
    this.dial = new Dial(this.canvas);
  }

  levels(levels) {
    if (this.app.state?.status !== 'connected' || this.app.state.muted) return;
    this.dial.push(levels);
    const now = performance.now();
    // Levels stop while the window is hidden. That gap is not silence.
    if (!(now - this.levelAt < 1000)) { this.heardAt = now; this.recent = []; }
    this.levelAt = now;
    this.recent.push(levels.peak_db);
    if (levels.peak_db > -66) this.heardAt = performance.now(); // even a quiet room is louder than this
    if (this.recent.length > 60) this.recent.shift(); // 3 seconds
    if (levels.clipping) this.clippedAt = performance.now();
    if (levels.clipping && this.verdict !== 'clipping') this.judgeLevel();
  }

  /** Turns decibels into one of four sentences. Slow on purpose, so the text does not flicker. */
  judgeLevel() {
    const { state } = this.app;
    if (state?.status !== 'connected' || state.muted || this.el.hidden || !(performance.now() - this.levelAt < 1000)) return;
    const loudest = this.recent.length ? Math.max(...this.recent) : -100;
    let verdict = 'good';

    if (this.clippedAt && performance.now() - this.clippedAt < 3000) verdict = 'clipping';
    else if (performance.now() - this.heardAt > 5000) verdict = 'silent';
    else if (loudest < -52) verdict = 'quiet';
    else if (loudest < -36) verdict = 'low';
    if (verdict === this.verdict) return;
    this.verdict = verdict;
    this.showVerdict();
  }

  showVerdict() {
    const verdict = this.verdict ?? 'quiet';
    text(this.subText, t(`hero.${verdict}`));
    show(this.subIcon, ['clipping', 'low', 'silent'].includes(verdict));
    this.sub.classList.toggle('is-alarm', verdict === 'clipping');
  }

  updateHero(state) {
    const connected = state.status === 'connected';
    const lost = !connected && this.app.lostPhone;
    const mode = connected ? (state.muted ? 'muted' : 'live')
      : state.status === 'connecting' || lost ? 'connecting' : 'waiting';
    this.hero.dataset.mode = mode;
    this.dial.setMode(mode);
    if (mode !== 'live') { this.sub.classList.remove('is-alarm'); this.levelAt = undefined; this.recent = []; this.verdict = null; this.clippedAt = 0; }

    show(this.mute, connected);
    show(this.phoneRow, connected);
    show(this.pairButton, !connected && state.status !== 'starting' && state.status !== 'connecting');
    if (connected) {
      text(this.title, t(state.muted ? 'hero.muted' : 'hero.live'));
      if (state.muted) { text(this.subText, t('hero.muted_help')); show(this.subIcon, false); } else this.showVerdict();
      setIcon(this.muteIcon, state.muted ? 'mic-off' : 'mic');
      text(this.muteText, t(state.muted ? 'mute.off' : 'mute.on'));
      this.mute.setAttribute('aria-label', t(state.muted ? 'mute.off_label' : 'mute.on_label'));
      text(this.phoneName, state.phone?.name ?? '');
      const battery = state.phone?.battery ?? null;
      show(this.battery, battery !== null);
      if (battery !== null) {
        const low = battery <= 15;
        setIcon(this.batteryIcon, low ? 'alert' : 'battery');
        figure(this.batteryText, t(low ? 'phone.battery_low' : 'phone.battery'), percent(battery));
      }
      return;
    }

    show(this.subIcon, false);
    let title; let body;
    if (state.status === 'starting') [title, body] = [t('starting.title'), t('starting.body')];
    else if (lost) [title, body] = [t('reconnect.title', { name: lost }), t('reconnect.body')];
    else if (state.status === 'connecting') {
      [title, body] = [t('connecting.title', { name: state.phone?.name ?? t('connecting.phone') }), t('connecting.body')];
    } else {
      [title, body] = [t('wait.title'),
        state.paired.length === 1 ? t('wait.body', { name: state.paired[0].name }) : t('wait.body_many')];
    }
    text(this.title, title);
    text(this.subText, body);
  }

  // --- Problems -----------------------------------------------------------

  buildProblem() {
    this.problemIcon = icon('alert');
    this.problemTitle = h('h1', { tabindex: '-1' });
    this.problemBody = h('p', {});
    this.problemNote = h('p', { class: 'note', role: 'status', hidden: true });
    this.problemActions = h('div', { class: 'actions' });
    this.problem = h('section', { class: 'problem', hidden: true },
      this.problemIcon,
      h('div', { role: 'alert' }, this.problemTitle, this.problemBody), this.problemNote, this.problemActions);
  }

  async retry() {
    const [ok, next] = await this.app.run(() => api.refreshDevices());
    if (ok) this.app.receive(next);
    return ok ? next : null;
  }

  note(key) { text(this.problemNote, t(key)); show(this.problemNote, true); }

  async checkCable() {
    if ((await this.retry())?.status === 'no_cable') this.note('no_cable.still');
  }

  installFailed(code) {
    if (code === 'cable_restart_needed') this.note('no_cable.restart');
    else if (code === 'cable_cancelled') this.note('no_cable.cancelled');
    else if (code === 'cable_not_bundled') { this.note('no_cable.not_bundled'); this.app.openUrl(CABLE_URL); }
    else this.note('no_cable.failed');
  }

  chooseOutput() { this.app.go('settings', { focus: 'output' }); }

  updateProblem(kind) {
    if (this.shownProblem === kind) return;
    this.shownProblem = kind;
    if (!kind) return;
    show(this.problemNote, false);
    text(this.problemTitle, t(`${kind}.title`));
    text(this.problemBody, t(`${kind}.body`));
    const actions = [];
    if (kind === 'no_cable') {
      setIcon(this.problemIcon, 'link-off');
      const install = button({
        label: t('no_cable.action'), kind: 'primary',
        onclick: async () => {
          const label = install.querySelector('span');
          install.disabled = true;
          text(label, t('no_cable.busy'));
          show(this.problemNote, false);
          try {
            await api.installCable();
            await this.checkCable();
          } catch (code) {
            this.installFailed(String(code));
          }
          install.disabled = false;
          text(label, t('no_cable.action'));
        },
      });
      actions.push(install,
        button({
          label: t('no_cable.check'), iconName: 'refresh',
          onclick: () => this.checkCable(),
        }),
        button({ label: t('no_cable.other'), kind: 'quiet', onclick: () => this.chooseOutput() }));
    } else {
      const problem = PROBLEMS[kind];
      setIcon(this.problemIcon, problem.icon);
      actions.push(button({ label: t(problem.action ?? 'action.retry'), iconName: 'refresh', kind: 'primary', onclick: () => this.retry() }));
      if (problem.choose) actions.push(button({ label: t('error.choose'), onclick: () => this.chooseOutput() }));
      if (problem.report) actions.push(button({ label: t('error.report'), iconName: 'external-link', onclick: () => this.app.openUrl(ISSUES_URL) }));
    }
    this.problemActions.replaceChildren(...actions);
  }

  // --- Sound --------------------------------------------------------------

  buildSound() {
    this.gainValue = h('output', { class: 'num', for: 'gain' });
    this.gain = h('input', {
      type: 'range', id: 'gain', min: '-20', max: '20', step: '1', class: 'range',
      oninput: () => {
        this.showGain(this.gain.valueAsNumber);
        clearTimeout(this.gainTimer);
        this.gainTimer = setTimeout(() => this.saveGain(), 120);
      },
      onchange: () => this.saveGain(),
    });
    this.gainReset = h('button', {
      type: 'button', class: 'icon-btn', 'aria-label': t('gain.reset'), title: t('gain.reset'),
      onclick: () => { this.gain.value = '0'; this.gain.focus(); this.saveGain(); },
    }, icon('refresh'));
    this.noise = toggle({ label: t('noise.label'), help: t('noise.help'), onchange: (on) => this.app.saveSettings({ noise_suppression: on }) });
    return h('section', { class: 'group' },
      h('div', { class: 'gain' },
        h('div', { class: 'gain-head' }, h('label', { for: 'gain', class: 'row-label' }, t('gain.label')), this.gainReset, this.gainValue),
        this.gain,
        h('div', { class: 'gain-scale', 'aria-hidden': 'true' }, Array.from({ length: 9 }, () => h('span')))),
      this.noise.el);
  }

  saveGain() {
    clearTimeout(this.gainTimer);
    this.gainTimer = 0;
    const value = this.gain.valueAsNumber;
    if (value !== this.app.state.settings.gain_db) this.app.saveSettings({ gain_db: value });
  }

  showGain(value) {
    const label = `${value > 0 ? '+' : value < 0 ? '\u2212' : ''}${number(Math.abs(value))} dB`;
    text(this.gainValue, label);
    this.gain.setAttribute('aria-valuetext', label);
    // The filled part goes from 0 dB in the middle to the thumb.
    const at = (value + 20) / 40;
    this.gain.style.setProperty('--from', String(Math.min(at, 0.5)));
    this.gain.style.setProperty('--to', String(Math.max(at, 0.5)));
    this.gainReset.disabled = value === 0;
  }

  // --- Connection ---------------------------------------------------------

  buildQuality() {
    this.qualityIcon = icon('wifi');
    this.qualityTitle = h('p', { class: 'row-label' });
    this.qualityHelp = h('p', { class: 'help' });
    const item = (key) => {
      const value = h('dd', { class: 'num' });
      return [value, h('div', {}, h('dt', {}, t(key)), value)];
    };
    const [latency, latencyRow] = item('quality.latency');
    const [loss, lossRow] = item('quality.loss');
    const [jitter, jitterRow] = item('quality.jitter');
    this.numbers = { latency, loss, jitter };
    this.quality = h('section', { class: 'group quality' },
      h('div', { class: 'quality-head' }, this.qualityIcon, h('div', {}, this.qualityTitle, this.qualityHelp)),
      h('details', {}, h('summary', {}, icon('chevron'), h('span', {}, t('quality.details'))),
        h('dl', {}, latencyRow, lossRow, jitterRow)));
    return this.quality;
  }

  updateQuality(stats) {
    let grade = 'measuring';
    if (stats) {
      const { latency_ms: latency, loss_pct: loss } = stats;
      // In stable mode the extra delay is what the user asked for.
      const spare = this.app.state.settings.buffer === 'stable' ? 60 : 0;
      grade = loss > 5 || latency > 180 + spare ? 'poor' : loss > 1 || latency > 90 + spare ? 'fair' : 'good';
    }
    this.quality.dataset.grade = grade;
    setIcon(this.qualityIcon, grade === 'poor' ? 'alert' : 'wifi');
    text(this.qualityTitle, t(`quality.${grade}`));
    text(this.qualityHelp, t(`quality.${grade}_help`));
    text(this.numbers.latency, stats ? `${number(stats.latency_ms)} ms` : '–');
    text(this.numbers.loss, stats ? `${number(stats.loss_pct, 1)} %` : '–');
    text(this.numbers.jitter, stats ? `${number(stats.jitter_ms, 1)} ms` : '–');
  }

  // --- How to use it ------------------------------------------------------

  buildUse() {
    this.useText = h('p', { class: 'use-where', 'aria-live': 'polite' }, t('use.discord'));
    const apps = choice({
      label: t('use.tabs'), hideLabel: true,
      options: [
        { value: 'discord', label: 'Discord' }, { value: 'zoom', label: 'Zoom' },
        { value: 'obs', label: 'OBS' }, { value: 'other', label: t('use.other_tab') },
      ],
      onchange: (value) => text(this.useText, t(`use.${value}`)),
    });
    apps.set('discord');
    this.useName = h('span');
    this.useCable = h('div', { class: 'use-cable' },
      h('p', { class: 'use-pick' }, h('span', {}, t('use.pick')), h('strong', {}, icon('mic'), this.useName)),
      apps.el, this.useText);
    this.useOther = h('p', { hidden: true });
    return h('section', { class: 'group use' }, h('h2', {}, t('use.title')), this.useCable, this.useOther);
  }

  updateUse(state) {
    const chosen = state.settings.output_device;
    const device = chosen && state.output_devices.find((d) => d.id === chosen);
    const elsewhere = Boolean(device && !device.is_cable);
    text(this.useName, state.cable_mic?.name ?? 'CABLE Output');
    show(this.useCable, !elsewhere);
    show(this.useOther, elsewhere);
    if (elsewhere) text(this.useOther, t('use.not_cable', { name: device.name }));
  }

  // --- Test recording -----------------------------------------------------

  buildRecorder() {
    this.recButton = button({ label: t('rec.start'), iconName: 'record', onclick: () => this.toggleRecording() });
    this.recTime = h('span', { class: 'num rec-time', hidden: true });
    this.recHelp = h('p', { class: 'help', id: 'rec-help' });
    this.recButton.setAttribute('aria-describedby', 'rec-help');
    this.recFile = h('span', {});
    this.recSaved = h('div', { class: 'rec-saved', role: 'status' });
    this.recSavedRow = [this.recFile, button({
      label: t('rec.open'), iconName: 'folder', kind: 'quiet', onclick: () => this.app.run(() => api.openRecordings(), 'fail.folder'),
    })];
    this.recorder = h('section', { class: 'group recorder' },
      h('div', { class: 'recorder-text' }, h('h2', {}, t('rec.title')), this.recHelp),
      h('div', { class: 'recorder-actions' }, this.recButton, this.recTime), this.recSaved);
    return this.recorder;
  }

  async toggleRecording() {
    if (this.recBusy) return;
    this.recBusy = true;
    if (this.app.state.recording) {
      const [ok, path] = await this.app.run(() => api.stopRecording(), 'fail.record');
      if (ok && path) {
        text(this.recFile, t('rec.saved', { file: path.split(/[\\/]/).pop() }));
        this.recSaved.replaceChildren(...this.recSavedRow);
      }
    } else {
      this.recSaved.replaceChildren();
      await this.app.run(() => api.startRecording(), 'fail.record');
    }
    this.recBusy = false;
  }

  updateRecorder({ recording }) {
    if (recording === this.wasRecording) return;
    this.wasRecording = recording;
    this.recButton.replaceChildren(icon(recording ? 'stop' : 'record'), h('span', {}, t(recording ? 'rec.stop' : 'rec.start')));
    clearInterval(this.recTimer);
    show(this.recTime, recording);
    if (!recording) return;
    const start = performance.now();
    const tick = () => {
      const s = Math.floor((performance.now() - start) / 1000);
      text(this.recTime, `${Math.floor(s / 60)}:${String(s % 60).padStart(2, '0')}`);
    };
    tick();
    this.recTimer = setInterval(tick, 500);
  }

  // ------------------------------------------------------------------------

  update(state) {
    const problem = state.status === 'no_cable' ? 'no_cable'
      : state.status === 'error' ? (PROBLEMS[state.error] ? state.error : 'internal') : null;
    const connected = state.status === 'connected';
    show(this.problem, Boolean(problem));
    show(this.hero, !problem);
    this.updateProblem(problem);
    if (!problem) this.updateHero(state);

    // Controls that need a voice only appear when there is one.
    this.el.classList.toggle('is-connected', connected);
    show(this.side, connected);
    show(this.recorder, connected || state.recording || this.recSaved.hasChildNodes());
    if (connected) {
      if (!this.gainTimer) this.gain.value = String(state.settings.gain_db);
      this.showGain(this.gain.valueAsNumber);
      this.noise.set(state.settings.noise_suppression);
      this.updateQuality(state.stats);
      this.updateUse(state);
    }
    // A muted phone sends nothing, so there would be nothing to record.
    this.recButton.disabled = !state.recording && (!connected || state.muted);
    text(this.recHelp, t(connected && state.muted ? 'rec.muted' : 'rec.help'));
    this.updateRecorder(state);
  }
}
