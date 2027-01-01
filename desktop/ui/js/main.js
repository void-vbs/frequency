import { api, hasBackend, on } from './api.js';
import { button, toast } from './controls.js';
import { h, icon, show } from './dom.js';
import { moveByDragging } from './drag.js';
import { currentLang, resolveLang, setLang, setPlatform, t } from './i18n.js';
import { HomeView } from './views/home.js';
import { PairingView } from './views/pairing.js';
import { SettingsView } from './views/settings.js';
import { VoicesView } from './views/voices.js';

const RECONNECT_WINDOW_MS = 60_000;

const app = {
  state: null,
  route: 'home', // 'home' | 'voices' | 'pair' | 'settings'
  lostPhone: null, // name of the phone that dropped a moment ago
  test: { file: null, since: null, busy: false }, // the test recording
  views: {},

  go(route, options = {}) {
    if (this.route === route && !options.focus) return;
    this.route = route;
    this.render();
    window.scrollTo(0, 0);
    this.views[this.shown()].focus(options.focus);
  },

  back() { this.go('home'); },

  /** First run has nothing else to offer than the code. */
  mustPair() {
    return this.state?.status === 'waiting' && this.state.paired.length === 0;
  },

  shown() {
    if (this.route === 'settings') return 'settings';
    if (this.route === 'pair' || this.mustPair()) return 'pair';
    return this.route === 'voices' ? 'voices' : 'home';
  },

  /** Applies at once and undoes it if the PC side says no. */
  async saveSettings(patch) {
    this.receive({ ...this.state, settings: { ...this.state.settings, ...patch } });
    try {
      this.receive(await api.updateSettings(patch));
    } catch (error) {
      console.error('update_settings', error);
      toast(t('fail.settings'), 'error');
      this.receive(await api.getState());
    }
  },

  setMuted(muted) { return this.run(() => api.setMuted(muted)); },

  async disconnect() {
    this.leaving = true;
    const [ok] = await this.run(() => api.disconnect());
    if (!ok) this.leaving = false;
  },

  async openUrl(url) {
    try { await api.openUrl(url); } catch { toast(t('fail.link', { url }), 'error'); }
  },

  /** Runs a command and tells the user when it fails. Returns [ok, value or error code]. */
  async run(command, failKey = 'fail.generic') {
    try {
      return [true, await command()];
    } catch (error) {
      console.error(error);
      const code = String(error);
      const key = typeof failKey === 'function' ? failKey(code) : failKey;
      if (key) toast(t(key), 'error');
      return [false, code];
    }
  },

  receive(next) {
    if (!next) return;
    const before = this.state;
    if (before?.status === 'connected' && next.status !== 'connected') {
      this.lostPhone = this.leaving ? null : before.phone?.name ?? null;
      this.leaving = false;
      clearTimeout(this.lostTimer);
      this.lostTimer = setTimeout(() => { this.lostPhone = null; this.render(); }, RECONNECT_WINDOW_MS);
    }
    if (next.status === 'connected') this.lostPhone = null;
    this.state = next;
    setPlatform(next.platform);

    const { theme } = next.settings;
    if (before?.settings.theme !== theme) {
      if (theme === 'system') delete document.documentElement.dataset.theme;
      else document.documentElement.dataset.theme = theme;
      this.views.home?.themeChanged();
    }
    const lang = resolveLang(next.settings.lang);
    const rebuilt = this.root && lang !== currentLang();
    if (!this.root || rebuilt) { setLang(lang); this.build(); }
    this.render();
    if (rebuilt && this.route === 'settings') this.views.settings.focus('lang');
  },

  build() {
    for (const view of Object.values(this.views)) view.destroy?.();
    this.views = { home: new HomeView(this), pair: new PairingView(this), settings: new SettingsView(this), voices: new VoicesView(this) };
    this.settingsButton = h('button', {
      type: 'button', class: 'icon-btn', 'aria-label': t('nav.settings'), title: t('nav.settings'),
      onclick: () => this.go('settings'),
    }, icon('settings'));
    this.backButton = button({ label: t('nav.back'), iconName: 'back', kind: 'quiet', onclick: () => this.back() });
    this.brand = h('div', { class: 'brand' },
      h('img', { src: 'assets/icon.svg', alt: '', width: '32', height: '32' }), h('span', {}, 'Frequency'));
    const tab = (route) => h('button', { type: 'button', class: 'tab', onclick: () => this.go(route) }, t(`nav.${route}`));
    this.tabs = { home: tab('home'), voices: tab('voices') };
    this.nav = h('nav', { class: 'tabs', 'aria-label': t('nav.label') }, Object.values(this.tabs));
    this.root = document.getElementById('app');
    this.header = h('header', { class: 'top' }, this.brand, this.backButton, this.nav, h('span', { class: 'grow' }), this.settingsButton);
    this.root.replaceChildren(this.header,
      h('main', {}, Object.values(this.views).map((v) => v.el)),
      h('div', { id: 'toast', class: 'toast', role: 'status' }));
  },

  render() {
    if (!this.state || !this.root) return;
    const shown = this.shown();
    for (const [name, view] of Object.entries(this.views)) {
      show(view.el, name === shown);
      if (name === shown) view.update(this.state);
      else view.leave?.();
    }
    const canGoBack = shown === 'settings' || (shown === 'pair' && !this.mustPair());
    show(this.backButton, canGoBack);
    show(this.brand, !canGoBack);
    show(this.nav, shown in this.tabs);
    for (const [name, tab] of Object.entries(this.tabs)) {
      if (name === shown) tab.setAttribute('aria-current', 'page'); else tab.removeAttribute('aria-current');
    }
    this.header.classList.toggle('is-narrow', shown === 'settings');
    show(this.settingsButton, shown !== 'settings');
  },
};

function onKey(event) {
  if (event.defaultPrevented || event.ctrlKey || event.altKey || event.metaKey || event.repeat) return;
  if (document.querySelector('dialog[open]')) return;
  if (event.key === 'Escape' && app.backButton && !app.backButton.hidden) { app.back(); return; }
  // Lists jump to an option by its first letter, so M belongs to them.
  if (event.key.toLowerCase() === 'm' && !event.target.closest?.('select') && app.state?.status === 'connected') {
    app.setMuted(!app.state.muted);
  }
}

async function start() {
  setLang(resolveLang('auto'));
  if (!hasBackend()) {
    document.getElementById('app').append(h('p', { class: 'no-backend' }, t('fail.backend')));
    return;
  }
  document.addEventListener('keydown', onKey);
  moveByDragging(() => app.state?.tiling && app.state.settings.floating_window);
  await Promise.all([
    on('state', (state) => app.receive(state)),
    on('levels', (levels) => app.views.home?.levels(levels)),
    on('paired', ({ name }) => {
      if (app.route === 'pair') app.go('home');
      toast(t('pair.done', { name }));
    }),
  ]);
  app.receive(await api.getState());
  const view = new URLSearchParams(location.search).get('view');
  if (['settings', 'pair', 'voices'].includes(view)) app.go(view);
}

start().catch((error) => {
  console.error(error);
  document.getElementById('app').replaceChildren(
    h('p', { class: 'no-backend', role: 'alert' }, `${t('internal.title')}. ${t('internal.body')}`));
});
