// The only file that talks to the Rust side. See docs/ARCHITECTURE.md.

const tauri = () => window.__TAURI__;

export const hasBackend = () => Boolean(window.__TAURI__?.core);

export const invoke = (command, args) => tauri().core.invoke(command, args);

export const on = (event, handler) => tauri().event.listen(event, (e) => handler(e.payload));

export const api = {
  getState: () => invoke('get_state'),
  updateSettings: (patch) => invoke('update_settings', { patch }),
  startPairing: () => invoke('start_pairing'),
  cancelPairing: () => invoke('cancel_pairing'),
  setMuted: (muted) => invoke('set_muted', { muted }),
  disconnect: () => invoke('disconnect'),
  forgetPhone: (id) => invoke('forget_phone', { id }),
  refreshDevices: () => invoke('refresh_devices'),
  installCable: () => invoke('install_cable'),
  renameCableMic: (original) => invoke('rename_cable_mic', { original }),
  startRecording: () => invoke('start_recording'),
  stopRecording: () => invoke('stop_recording'),
  readRecording: () => invoke('read_recording'),
  downloadVoices: () => invoke('download_voices'),
  cancelVoices: () => invoke('cancel_voices'),
  removeVoices: () => invoke('remove_voices'),
  openRecordings: () => invoke('open_recordings'),
  openUrl: (url) => invoke('open_url', { url }),
};
