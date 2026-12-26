# Frequency: brand guide

## The idea

An old radio only made sense when the needle found its station: the dial lit up
and a voice came through. Frequency does that with your phone and your PC.

One bold choice carries the brand: **the lamp**. When your voice is on air, the
live panel fills completely with warm dial light (`--live`). When you are muted,
the lamp goes out. Everything else stays quiet, in enamel greens and greys, so
nobody has to read a label to know whether they can be heard.

## Voice

Like a friend who knows about sound: short, calm, concrete. Say what is
happening and what to do next. Address the user as "tú" in Spanish. The radio is
in the drawing, not in the copy: no "stay tuned" jokes, and nothing cute in errors.

| Moment | Español | English |
|---|---|---|
| Waiting | Abre Frequency en tu teléfono | Open Frequency on your phone |
| Connecting | Conectando con Pixel 8 | Connecting to Pixel 8 |
| Connected | Te escuchan | You're live |
| Muted | Silenciado | Muted |
| Lost | Se perdió la conexión. Reconectando | Connection lost. Reconnecting |
| Clipping | Suena saturado. Baja el volumen del micrófono | Too loud. Lower the microphone volume |
| No cable | Falta el cable de audio virtual | The virtual audio cable is missing |

Sentence case, no exclamation marks, no emoji. A button says what it does:
"Silenciar", "Vincular teléfono", "Instalar cable". Pairing is "Vincular" in Spanish and "Pair" in English, everywhere.

## Colour roles

Values live in `tokens.css` and `tokens.json`. `check-tokens.mjs` checks every
pair below (text 4.5:1, graphics 3:1).

| Token | Use |
|---|---|
| `bg`, `surface`, `surface-raised`, `surface-sunken` | Page, panel, card or menu, inset or track |
| `line` / `line-strong` | Decorative divider / border of an input, switch or slider |
| `text`, `text-muted` | Text on any of the four backgrounds |
| `accent` + `accent-text` | The one main action per screen, and switches that are on |
| `accent-ink` | Links and accent-coloured text or icons on neutral backgrounds |
| `live` + `live-text` | The live panel, only while audio really flows |
| `live-ink`, `muted-ink` | Small state icons or dots on neutral backgrounds |
| `muted` + `muted-text` | The live panel while muted |
| `ok`, `warn`, `danger` | Status text and icons on neutral backgrounds |
| `danger` + `danger-text` | Filled destructive button |
| `wave-1`, `wave-2`, `wave-3`, `wave-clip` | Wave on `live` |
| `wave-idle` / `wave-muted` | Wave on neutral backgrounds / on `muted` |

`accent` is a fill. On light backgrounds it is too pale for text or thin icons:
use `accent-ink`. `wave-3` is decoration and never the only carrier of meaning.
On the live panel use `live-text` for all text, in both themes.
A state always has an icon and a word too, never colour alone.

## Type

Archivo (SIL Open Font License, `fonts/OFL.txt`), one variable file with weight
100 to 900 and width 62 to 125. Covers Spanish and English; other scripts use
the system font. The font has no `≈` or `→`; write "aprox." or "approx." instead.

- **Display** (state and screen titles): weight 700 to 800, width 118.
- **Text**: weight 420, labels and buttons 560, width 100.
- **Scale** (figures with their unit, never words): width 75, weight 560, with
  `font-variant-numeric: tabular-nums`.

In CSS set width with `font-stretch: 118%`. In Compose use
`FontVariation.width(118f)` with `fonts/archivo-variable.ttf`.

## Shape

- Straight ticks and one needle, taken from the dial. Strokes end round.
- Big calm panels (`radius-xl`), controls at `radius-md`, the mute knob is a circle.
- Flat colour. No gradients, blur, glow or glass. Depth comes from surface steps
  and a 1 px `line`; a shadow only on things that float.
- Touch targets at least 48 dp on Android, 40 px on Windows.

## The live wave is a tuning dial

A full-width row of vertical ticks on one centre line, with a needle in the
middle. The mute knob sits on the needle, like the knob of a radio.

Geometry: tick 3 px wide, 9 px apart, round ends. At rest a tick is 8 px tall and
every fifth one 16 px, so silence looks like a dial scale. The needle is 4 px
wide and runs the full height of the panel, behind the knob.

Behaviour: the newest level enters at the needle and travels outwards to both
sides, one tick every 33 ms. Tick `n` steps from the needle shows
`level[n] * (1 - n / count) ^ 0.6`, added to its rest height, up to 80 % of the
panel. Ticks under the knob are
not drawn: count `n` from the knob's edge. Use the level in dB mapped from -54..0 to 0..1. Rise at once, fall
in about 180 ms. Draw ticks `wave-1` near the needle, `wave-2` from the middle
third outwards; `wave-3` only for the outermost ones.

| State | Panel | Ticks | Needle |
|---|---|---|---|
| Waiting | `surface` with a `line` border | Rest heights, `wave-idle`; the 5 nearest to the needle rise up to 12 px | Sweeps slowly from side to side, 6 s each way, staying 32 px inside the panel, `accent-ink` |
| Connecting | Same | Same | Sweeps in 1.6 s within the middle third |
| Connected | Fills with `live` from the needle outwards, `dur-slow` | Follow the voice | Locks to the centre with `ease-tune`, `dur-tune`; `wave-1` |
| Muted | `muted`, in `dur-fast` | Settle to rest heights, `wave-muted`, completely still | Stays centred, `wave-muted` |
| Clipping | Stays `live` | The ticks that clipped are drawn in `wave-clip` for 600 ms and all the others in `wave-1`, plus the notice as a solid chip (`live-text` fill, `live` text) | No change |
| Reconnecting | Back to waiting | Back to waiting | Sweeps as in connecting |

With reduced motion the needle rests in the centre, the panel changes at once and
the ticks only change height in place, without travelling.

Never animate a fake voice: movement in the ticks means there is real sound.

## Logo

A microphone whose cradle is a tuning dial: nine ticks, and the long one in the
centre is both the needle and the stand. On the lamp colour it is the app icon.

| File | Use |
|---|---|
| `logo.svg` | Icon plus name; adapts to dark pages |
| `logo-mono.svg`, `mark-mono.svg`, `wordmark.svg` | One colour, `currentColor` |
| `icon.svg` | App icon from 32 px up |
| `icon-small.svg` | The same icon redrawn for 24 px and below, where ticks would blur |
| `tray/*.svg` | Tray: lamp on (connected), hollow microphone (waiting), slash (muted) |
| `icons/*.svg` | Interface icons, 24 px grid, 2 px round strokes, `currentColor` |

Keep clear space around the logo equal to the width of the capsule. After
changing any SVG run `build.mjs`; its first lines say how.

## Do and don't

- Do let the live panel be the only large area of `live` on screen.
- Do keep one primary button per view.
- Don't use `live` for promotions, badges or decoration.
- Don't use red for muted. Red means clipping, an error or something destructive.
- Don't put text over the moving ticks.
- Don't redraw, tilt, outline or recolour the logo; use `logo-mono.svg` in one colour.
