// The voices of the voice changer. The ids are those of docs/ARCHITECTURE.md.

export const VOICES = [
  { id: 'natural', icon: 'mic' },
  { id: 'deep', icon: 'voice-deep' },
  { id: 'high', icon: 'voice-high' },
  { id: 'feminine', icon: 'voice-feminine' },
  { id: 'anime', icon: 'voice-anime' },
  { id: 'squirrel', icon: 'voice-squirrel' },
  { id: 'giant', icon: 'voice-giant' },
  { id: 'monster', icon: 'voice-monster' },
  { id: 'robot', icon: 'voice-robot' },
  { id: 'alien', icon: 'voice-alien' },
  { id: 'radio', icon: 'voice-radio' },
  { id: 'telephone', icon: 'voice-telephone' },
  { id: 'cave', icon: 'voice-cave' },
];

/** What a voice starts with. */
export const PLAIN = { voice_pitch: 0, voice_formant: 0, voice_intensity: 100 };

export const voiceOf = (settings) => VOICES.find((v) => v.id === settings.voice) ?? VOICES[0];
