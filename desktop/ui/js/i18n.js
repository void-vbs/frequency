import es from './lang/es.js';
import en from './lang/en.js';

const dictionaries = { es, en };
let lang = 'en';
let platform = '';

export function resolveLang(setting) {
  if (setting === 'es' || setting === 'en') return setting;
  return (navigator.languages?.[0] ?? navigator.language ?? 'en').toLowerCase().startsWith('es') ? 'es' : 'en';
}

export function setLang(next) {
  lang = next;
  document.documentElement.lang = next;
}

/** 'windows' or 'linux'. A text can have its own version for one: 'key@linux'. */
export function setPlatform(next) { platform = next; }

export const currentLang = () => lang;

/** t('key', { name: 'x' }) replaces {name}. A missing key shows itself, so it gets noticed. */
export function t(key, vars) {
  const raw = dictionaries[lang][`${key}@${platform}`] ?? dictionaries[lang][key] ?? dictionaries.en[key] ?? key;
  return vars ? raw.replace(/\{(\w+)\}/g, (_, k) => String(vars[k] ?? _)) : raw;
}

export const percent = (value) =>
  new Intl.NumberFormat(lang, { style: 'percent', maximumFractionDigits: 0 }).format(value / 100);

export const number = (value, digits = 0) =>
  new Intl.NumberFormat(lang, { minimumFractionDigits: digits, maximumFractionDigits: digits }).format(value);

/** "hace 3 días" / "3 days ago". Accepts seconds or milliseconds. */
export function ago(stamp) {
  if (!stamp) return '';
  const ms = stamp < 1e11 ? stamp * 1000 : stamp;
  const minutes = Math.round((ms - Date.now()) / 60000);
  const rtf = new Intl.RelativeTimeFormat(lang, { numeric: 'auto' });
  if (Math.abs(minutes) < 60) return rtf.format(minutes, 'minute');
  if (Math.abs(minutes) < 60 * 24) return rtf.format(Math.round(minutes / 60), 'hour');
  return rtf.format(Math.round(minutes / 1440), 'day');
}
