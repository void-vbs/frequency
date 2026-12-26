// Fake window.__TAURI__ for working on the interface in a browser.
// ?state=<name>&theme=light|dark&lang=es|en&view=settings|voices&voice=robot&ai=ready|missing|downloading|unsupported&slow&freeze=1&renamed=1&rename=<error code>
(() => {
  if (window.__TAURI__ || !['localhost', '127.0.0.1'].includes(location.hostname)) return;
  const q = new URLSearchParams(location.search);
  const name = q.get('state') ?? 'connected';

  const phone = { id: 'a1', name: 'Pixel 8', battery: 82 };
  const cable = { id: 'cable', name: 'CABLE Input (VB-Audio Virtual Cable)', is_cable: true };
  const speakers = { id: 'spk', name: 'Altavoces (Realtek High Definition Audio)', is_cable: false };
  const micNamed = (renamed) => ({ name: renamed ? 'VB-Audio Virtual Cable (Frequency)' : 'CABLE Output (VB-Audio Virtual Cable)', renamed });
  const now = Math.floor(Date.now() / 1000);
  const state = {
    status: 'connected', error: null, version: '0.3.0', pc_name: 'ESCRITORIO', phone, muted: false, recording: false,
    cable_installed: true, cable_mic: micNamed(q.has('renamed')), stats: { latency_ms: 58, loss_pct: 0.1, jitter_ms: 4.2 },
    ai: { status: q.get('ai') ?? 'ready', progress: 42, too_slow: q.has('slow') },
    settings: {
      gain_db: 0, noise_suppression: true, studio: true, voice: q.get('voice') ?? 'natural', voice_pitch: Number(q.get('pitch') ?? 0), voice_formant: 0,
      voice_intensity: 100, buffer: 'balanced', output_device: null, autostart: false,
      close_to_tray: true, theme: q.get('theme') ?? 'system', lang: q.get('lang') ?? 'auto',
    },
    paired: [
      { id: 'a1', name: 'Pixel 8', last_seen: now },
      { id: 'b2', name: 'Galaxy A54 de la sala de grabación con un nombre muy largo', last_seen: now - 86400 * 3 },
    ],
    output_devices: [cable, speakers],
  };
  const off = { phone: null, stats: null };
  const presets = {
    connected: {},
    quiet: {}, silent: {}, low: {}, clipping: {},
    fair: { stats: { latency_ms: 110, loss_pct: 1.8, jitter_ms: 14 } },
    poor: { stats: { latency_ms: 214, loss_pct: 8.4, jitter_ms: 38 } },
    measuring: { stats: null },
    muted: { muted: true },
    recording: { recording: true },
    speakers: { settings: { ...state.settings, output_device: 'spk' } },
    lowbattery: { phone: { ...phone, battery: 9 } },
    longname: { phone: { ...phone, name: state.paired[1].name } },
    starting: { ...off, status: 'starting' },
    pairing: { ...off, status: 'waiting', paired: [] },
    pairfail: { ...off, status: 'waiting', paired: [] },
    waiting: { ...off, status: 'waiting' },
    connecting: { ...off, status: 'connecting' },
    reconnecting: {},
    no_cable: { ...off, status: 'no_cable', cable_installed: false, cable_mic: null, output_devices: [speakers] },
    port_in_use: { ...off, status: 'error', error: 'port_in_use' },
    device_lost: { ...off, status: 'error', error: 'device_lost', settings: { ...state.settings, output_device: 'gone' } },
    audio_failed: { ...off, status: 'error', error: 'audio_failed' },
    internal: { ...off, status: 'error', error: 'internal' },
  };
  Object.assign(state, presets[name] ?? {});

  const isAi = (voice) => voice.startsWith('ai_');
  const listeners = {};
  const emit = (event, payload) => (listeners[event] ?? []).forEach((f) => f({ event, payload }));
  const push = (patch) => { Object.assign(state, patch); emit('state', structuredClone(state)); };
  const wait = (ms) => new Promise((r) => setTimeout(r, ms));

  // Looks like a QR code, but it is only noise with finder squares. It cannot be scanned.
  const fakeQr = () => {
    const n = 45; let d = '';
    const inFinder = (x, y) => (x < 8 && y < 8) || (x > n - 9 && y < 8) || (x < 8 && y > n - 9);
    for (let y = 0; y < n; y++) for (let x = 0; x < n; x++) if (!inFinder(x, y) && Math.random() < 0.48) d += `M${x} ${y}h1v1h-1z`;
    const f = (x, y) => `<path fill="none" stroke="#000" d="M${x + 0.5} ${y + 0.5}h6v6h-6z"/><path d="M${x + 2} ${y + 2}h3v3h-3z"/>`;
    return `<svg xmlns="http://www.w3.org/2000/svg" viewBox="-4 -4 ${n + 8} ${n + 8}" shape-rendering="crispEdges"><path fill="#fff" d="M-4-4h${n + 8}v${n + 8}H-4z"/><path d="${d}"/>${f(0, 0)}${f(n - 7, 0)}${f(0, n - 7)}</svg>`;
  };

  const commands = {
    get_state: () => structuredClone(state),
    update_settings: ({ patch }) => { state.settings = { ...state.settings, ...patch }; push({}); return structuredClone(state); },
    start_pairing: async () => {
      await wait(150);
      if (name === 'pairfail') throw 'pairing_failed';
      return { qr_svg: fakeQr(), uri: 'frequency://pair?v=1', expires_in: Number(q.get('expires') ?? 120) };
    },
    cancel_pairing: () => {},
    set_muted: ({ muted }) => push({ muted }),
    disconnect: () => push({ ...off, status: 'waiting' }),
    forget_phone: ({ id }) => push({ paired: state.paired.filter((p) => p.id !== id) }),
    refresh_devices: async () => { await wait(300); return structuredClone(state); },
    install_cable: async () => { await wait(2500); push({ status: 'waiting', cable_installed: true, cable_mic: micNamed(false), output_devices: [cable, speakers] }); },
    rename_cable_mic: async ({ original }) => { // ?rename=cable_cancelled fails with that code
      await wait(800);
      if (q.has('rename')) throw q.get('rename');
      push({ cable_mic: micNamed(!original) });
      return structuredClone(state);
    },
    start_recording: () => push({ recording: true }),
    stop_recording: () => { push({ recording: false }); return 'C:\\Users\\tu\\Music\\Frequency\\Frequency 2026-12-26 10.32.05.wav'; },
    // A second of silence, so that nothing sounds while testing.
    read_recording: () => {
      const wav = new DataView(new ArrayBuffer(44 + 16000));
      const word = (at, s) => [...s].forEach((c, k) => wav.setUint8(at + k, c.charCodeAt(0)));
      word(0, 'RIFF'); wav.setUint32(4, 36 + 16000, true); word(8, 'WAVEfmt '); wav.setUint32(16, 16, true);
      wav.setUint16(20, 1, true); wav.setUint16(22, 1, true); wav.setUint32(24, 8000, true); wav.setUint32(28, 16000, true);
      wav.setUint16(32, 2, true); wav.setUint16(34, 16, true); word(36, 'data'); wav.setUint32(40, 16000, true);
      return wav.buffer;
    },
    download_voices: async () => {
      for (let progress = 0; progress <= 100; progress += 4) {
        push({ ai: { status: 'downloading', progress, too_slow: false } });
        await wait(120);
        if (state.ai.status !== 'downloading') throw 'download_cancelled';
      }
      push({ ai: { status: 'ready', progress: 0, too_slow: false } });
    },
    cancel_voices: () => push({ ai: { status: 'missing', progress: 0, too_slow: false } }),
    remove_voices: () => {
      state.settings = { ...state.settings, voice: isAi(state.settings.voice) ? 'natural' : state.settings.voice };
      push({ ai: { status: 'missing', progress: 0, too_slow: false } });
    },
    open_recordings: () => {},
    open_url: ({ url }) => { console.log('open_url', url); },
  };

  window.__TAURI__ = {
    core: { invoke: async (cmd, args = {}) => { if (!commands[cmd]) throw 'unknown_command'; return commands[cmd](args); } },
    event: { listen: async (event, f) => { (listeners[event] ??= []).push(f); return () => { listeners[event] = listeners[event].filter((x) => x !== f); }; } },
  };
  window.__mock = { state, push, emit };

  // Speech-like level: syllables inside phrases, with pauses.
  let i = 0;
  setInterval(() => {
    if (state.status !== 'connected' || state.muted) return;
    i++;
    const phrase = q.has('freeze') || i % 90 < 66 ? 1 : 0;
    const syllable = 0.55 + 0.45 * Math.sin(i * 0.9) * Math.sin(i * 0.37 + 1);
    let rms = phrase ? -46 + 30 * syllable + Math.random() * 5 : -68 + Math.random() * 4;
    if (name === 'quiet') rms = -70 + Math.random() * 3;
    if (name === 'silent') rms = -96;
    if (name === 'low') rms = -52 + Math.random() * 6;
    if (name === 'clipping') rms = -9 + Math.random() * 6;
    emit('levels', { rms_db: rms, peak_db: Math.min(0, rms + 9), clipping: name === 'clipping' && Math.random() < 0.6 });
  }, 50);
  if (name === 'reconnecting') setTimeout(() => push({ ...off, status: 'waiting' }), 400);
})();
