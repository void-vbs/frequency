import { api } from '../api.js';
import { button, choice, confirmDialog, toast, toggle } from '../controls.js';
import { figure, h, icon, show, text } from '../dom.js';
import { ago, t } from '../i18n.js';
import { CABLE_URL, REPO_URL } from '../links.js';

const PROJECTS = [
  ['Tauri', 'MIT / Apache-2.0'], ['snow', 'MIT / Apache-2.0'], ['cpal', 'Apache-2.0'], ['libpulse-binding', 'MIT / Apache-2.0'],
  ['DeepFilterNet', 'MIT / Apache-2.0'], ['nnnoiseless / RNNoise', 'BSD-3-Clause'], ['Archivo', 'SIL OFL 1.1'],
];

export class SettingsView {
  constructor(app) {
    this.app = app;
    const save = (key) => (value) => app.saveSettings({ [key]: value });
    const onWindows = app.state.platform === 'windows';
    this.title = h('h1', { tabindex: '-1' }, t('set.title'));

    this.output = h('select', {
      id: 'output', class: 'select', 'aria-describedby': 'output-help',
      onchange: () => app.saveSettings({ output_device: this.output.value || null }),
    });
    this.outputHelp = h('p', { class: 'help', id: 'output-help' });
    const refresh = h('button', {
      type: 'button', class: 'icon-btn icon-btn-line', 'aria-label': t('set.refresh'), title: t('set.refresh'),
      onclick: async () => { const [ok, next] = await app.run(() => api.refreshDevices()); if (ok) app.receive(next); },
    }, icon('refresh'));

    this.micName = h('p', { class: 'help' });
    this.micHelp = h('p', { class: 'help', id: 'mic-help' });
    this.micButton = button({ label: '', 'aria-describedby': 'mic-help', onclick: () => this.renameMic() });

    this.buffer = choice({
      label: t('set.buffer'), onchange: save('buffer'),
      options: ['low', 'balanced', 'stable'].map((value) => ({ value, label: t(`set.buffer.${value}`), help: t(`set.buffer.${value}_help`) })),
    });
    this.autostart = toggle({ label: t('set.autostart'), onchange: save('autostart') });
    this.tray = toggle({ label: t('set.tray'), help: t('set.tray_help'), onchange: save('close_to_tray') });
    this.floating = toggle({ label: t('set.floating'), help: t('set.floating_help'), onchange: save('floating_window') });
    this.theme = choice({
      label: t('set.theme'), onchange: save('theme'),
      options: ['system', 'light', 'dark'].map((value) => ({ value, label: t(`set.theme.${value}`) })),
    });
    this.lang = choice({
      label: t('set.lang'), onchange: save('lang'),
      options: [{ value: 'auto', label: t('set.lang.auto') }, { value: 'es', label: 'Español' }, { value: 'en', label: 'English' }],
    });
    this.phones = h('div', { class: 'phones' });
    this.version = h('p', { class: 'help' });

    const section = (key, ...children) => {
      const id = `s-${key}`;
      return h('section', { class: 'set-section', 'aria-labelledby': id },
        h('h2', { id }, t(`set.${key}`)), h('div', { class: 'group' }, ...children));
    };
    const link = (label, url) => button({ label, iconName: 'external-link', kind: 'quiet', onclick: () => app.openUrl(url) });

    this.el = h('div', { class: 'settings', hidden: true }, this.title,
      section('audio',
        h('div', { class: 'field' }, h('label', { for: 'output', class: 'row-label' }, t('set.output')),
          h('div', { class: 'field-line' }, h('div', { class: 'select-box' }, this.output, icon('chevron')), refresh), this.outputHelp),
        h('div', { class: 'row' },
          h('div', { class: 'row-text' }, h('p', { class: 'row-label' }, t('set.mic')), this.micName, this.micHelp), this.micButton),
        this.buffer.el),
      section('phones', this.phones,
        h('div', { class: 'actions' }, button({ label: t('phone.pair_other'), iconName: 'qr', onclick: () => app.go('pair') }))),
      section('app', this.theme.el, this.lang.el, this.autostart.el, this.tray.el, this.floating.el),
      section('about',
        h('div', { class: 'about' }, h('div', {}, h('p', { class: 'row-label' }, 'Frequency'), this.version),
          h('p', {}, t('about.what')), link(t('about.source'), REPO_URL)),
        ...(onWindows ? [h('div', { class: 'about' }, h('p', {}, t('about.cable')), link(t('about.cable_link'), CABLE_URL))] : []),
        h('details', { class: 'about' }, h('summary', {}, icon('chevron'), h('span', {}, t('about.licences'))),
          h('p', {}, t('about.licence_app', { licence: 'MIT' })), h('p', {}, t('about.licence_deps')),
          h('ul', {}, PROJECTS.map(([name, licence]) => h('li', {}, `${name}, ${licence}`))))));
  }

  focus(target) {
    if (target === 'output') this.output.focus();
    else if (target === 'lang') this.lang.el.querySelector('input:checked')?.focus();
    else this.title.focus({ preventScroll: true });
  }

  updateOutput(state) {
    const chosen = state.settings.output_device;
    const options = [['', t('set.output_auto')], ...state.output_devices.map((d) => [d.id, d.name])];
    const known = !chosen || state.output_devices.some((d) => d.id === chosen);
    if (!known) options.push([chosen, t('set.output_missing')]);
    const key = JSON.stringify(options);
    if (key !== this.outputKey) { // rebuilding an open list would close it
      this.outputKey = key;
      this.output.replaceChildren(...options.map(([value, label]) => h('option', { value }, label)));
    }
    this.output.value = chosen ?? '';
    const device = state.output_devices.find((d) => d.id === chosen);
    text(this.outputHelp, t(device && !device.is_cable ? 'set.feedback_warn' : 'set.output_help'));
  }

  updateMic({ cable_mic: mic, platform }) {
    text(this.micName, mic?.name ?? t('set.mic_missing'));
    text(this.micHelp, t(mic?.renamed ? 'set.mic_renamed_help' : 'set.mic_help'));
    text(this.micButton.querySelector('span'), t(mic?.renamed ? 'set.mic_restore' : 'set.mic_rename'));
    show(this.micHelp, Boolean(mic));
    show(this.micButton, Boolean(mic) && platform === 'windows'); // elsewhere the name is ours already
    this.micButton.disabled = Boolean(this.micBusy);
  }

  async renameMic() {
    if (this.micBusy) return;
    this.micBusy = true;
    this.micButton.disabled = true;
    const [ok, next] = await this.app.run(() => api.renameCableMic(this.app.state.cable_mic.renamed),
      (code) => ({ cable_cancelled: 'no_cable.cancelled', cable_mic_missing: 'fail.mic_missing' }[code] ?? 'fail.mic_name'));
    this.micBusy = false;
    this.app.receive(ok ? next : await api.getState());
    if (ok) toast(t('set.mic_done', { name: next.cable_mic?.name ?? '' }));
    this.micButton.focus();
  }

  updatePhones(state) {
    const live = state.status === 'connected' ? state.phone?.id : null;
    const key = JSON.stringify([state.paired, live]);
    if (key === this.phonesKey) return;
    this.phonesKey = key;
    if (!state.paired.length) {
      this.phones.replaceChildren(h('p', { class: 'help' }, t('set.phones_none')));
      return;
    }
    this.phones.replaceChildren(h('ul', {}, state.paired.map(({ id, name, last_seen: seen }) => h('li', { class: 'row' },
      icon('phone'),
      h('div', { class: 'row-text' }, h('p', { class: 'row-label' }, name),
        h('p', { class: 'help' }, id === live ? t('set.phone_now') : seen ? t('set.phone_seen', { when: ago(seen) }) : t('set.phone_never'))),
      button({ label: t('set.forget'), 'aria-label': t('set.forget_label', { name }), onclick: () => this.forget(id, name) })))));
  }

  async forget(id, name) {
    const yes = await confirmDialog({
      title: t('forget.title', { name }), body: t('forget.body'), action: t('forget.action'), cancel: t('action.cancel'),
    });
    if (!yes) return;
    const [ok] = await this.app.run(() => api.forgetPhone(id));
    if (!ok) return;
    this.app.receive(await api.getState());
    toast(t('forget.done', { name }));
    this.title.focus({ preventScroll: true });
  }

  update(state) {
    const { settings } = state;
    this.updateOutput(state);
    this.updateMic(state);
    this.buffer.set(settings.buffer);
    this.autostart.set(settings.autostart);
    this.tray.set(settings.close_to_tray);
    show(this.floating.el, state.tiling); // the others float every window
    this.floating.set(settings.floating_window);
    this.theme.set(settings.theme);
    this.lang.set(settings.lang);
    this.updatePhones(state);
    figure(this.version, t('about.version'), state.version);
    show(this.version, Boolean(state.version));
  }
}
