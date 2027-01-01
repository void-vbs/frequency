import { api } from '../api.js';
import { button, toast } from '../controls.js';
import { figure, h, icon, show, text } from '../dom.js';
import { t } from '../i18n.js';
import { DOWNLOAD_URL } from '../links.js';

/** The code lives only while this view is on screen. */
export class PairingView {
  constructor(app) {
    this.app = app;
    this.active = false;
    this.run = 0; // a newer request makes older answers useless

    this.title = h('h1', { tabindex: '-1' }, t('pair.title'));
    this.image = h('img', { class: 'qr-image', alt: '', hidden: true, draggable: 'false' });
    this.busy = h('div', { class: 'qr-busy' }, h('span', {}, t('pair.renewing')));
    this.failedText = h('span', {}, t('pair.failed'));
    this.failed = h('div', { class: 'qr-busy', role: 'alert', hidden: true },
      icon('alert'), this.failedText,
      button({ label: t('pair.new'), kind: 'primary', onclick: () => this.request() }));
    this.expires = h('p', { class: 'qr-expires' });

    const step = (key) => h('li', {}, h('span', {}, t(key)));
    this.el = h('section', { class: 'pairing', hidden: true },
      h('div', { class: 'pairing-text' }, this.title,
        h('ol', { class: 'steps' }, step('pair.step1'), step('pair.step2'), step('pair.step3'))),
      h('div', { class: 'pairing-code' },
        h('div', { class: 'qr' }, this.image, this.busy, this.failed), this.expires),
      h('details', { class: 'pairing-help' }, h('summary', {}, icon('chevron'), h('span', {}, t('pair.trouble'))), h('p', {}, t('pair.trouble_help'))),
      h('div', { class: 'pairing-foot' }, h('p', {}, t('pair.privacy')),
        button({ label: t('pair.download'), iconName: 'external-link', kind: 'quiet', onclick: () => app.openUrl(DOWNLOAD_URL) })));
    this.allow = button({ label: t('firewall.action'), iconName: 'wifi', kind: 'primary', onclick: () => this.openFirewall() });
    this.firewallNote = h('p', { class: 'help', role: 'alert', hidden: true });
    this.firewall = h('section', { class: 'group pairing-firewall', hidden: true },
      h('h2', {}, t('firewall.title')), h('p', {}, t('firewall.body')), this.firewallNote, h('div', { class: 'actions' }, this.allow));
    this.el.querySelector('.pairing-code').before(this.firewall);
    this.onVisible = () => { if (this.active && !document.hidden && this.stale) this.request(); };
    document.addEventListener('visibilitychange', this.onVisible);
  }

  destroy() {
    this.leave();
    document.removeEventListener('visibilitychange', this.onVisible);
  }

  focus() { this.title.focus({ preventScroll: true }); }

  update(state) {
    text(this.title, t(state.paired.length ? 'pair.title_other' : 'pair.title'));
    this.pcName = state.pc_name;
    show(this.firewall, Boolean(state.firewall));
    if (!this.active) { this.active = true; this.request(); }
  }

  async openFirewall() {
    this.allow.disabled = true;
    show(this.firewallNote, false);
    try {
      this.app.receive(await api.openFirewall());
      toast(t('firewall.done'));
    } catch (code) {
      text(this.firewallNote, t(String(code) === 'firewall_cancelled' ? 'firewall.cancelled' : 'firewall.failed', { name: this.app.state.firewall }));
      show(this.firewallNote, true);
    }
    this.allow.disabled = false;
  }

  leave() {
    if (!this.active) return;
    this.active = false;
    this.run++;
    clearInterval(this.timer);
    this.image.removeAttribute('src');
    api.cancelPairing().catch(() => {});
  }

  phase(name) {
    show(this.image, name === 'ready');
    show(this.busy, name === 'busy');
    show(this.failed, name === 'failed');
    if (name !== 'ready') text(this.expires, '\u00a0');
  }

  async request() {
    const run = ++this.run;
    this.stale = false;
    clearInterval(this.timer);
    this.phase('busy');
    try {
      const { qr_svg: svg, expires_in: seconds } = await api.startPairing();
      if (run !== this.run) return;
      // As an image the SVG cannot run anything or touch the page.
      this.image.src = `data:image/svg+xml;charset=utf-8,${encodeURIComponent(svg)}`;
      this.image.alt = t('pair.qr', { name: this.pcName });
      await this.image.decode();
      if (run !== this.run) return;
      this.phase('ready');
      this.countdown(performance.now() + seconds * 1000);
    } catch (error) {
      if (run !== this.run) return;
      console.error('start_pairing', error);
      text(this.failedText, t(String(error) === 'pairing_unavailable' ? 'pair.no_network' : 'pair.failed'));
      this.phase('failed');
    }
  }

  countdown(end) {
    const tick = () => {
      const left = Math.max(0, Math.ceil((end - performance.now()) / 1000));
      if (left === 0) {
        clearInterval(this.timer);
        // Nobody is looking: wait until they come back to make a new one.
        if (document.hidden) { this.stale = true; this.phase('busy'); } else this.request();
        return;
      }
      const time = `${Math.floor(left / 60)}:${String(left % 60).padStart(2, '0')}`;
      figure(this.expires, t('pair.expires'), time);
    };
    this.timer = setInterval(tick, 1000);
    tick();
  }
}
