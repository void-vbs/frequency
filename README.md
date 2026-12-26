<p align="center"><img src="design/readme-banner.svg" alt="Frequency: tu teléfono Android como micrófono de Windows" width="100%"></p>

# Frequency

**Usa tu teléfono Android como micrófono de tu PC con Windows, por Wi-Fi.** Gratis, de código abierto, sin anuncios y sin cuentas.

[English below](#english)

> **Versión 0.3.0, prototipo.** La versión anterior se probó con un teléfono real y Discord, en una sola PC. Si algo falla, cuéntalo en [Issues](../../issues).

## Instalación rápida

Necesitas Windows 10 u 11 de 64 bits, un teléfono con Android 8 o posterior, y los dos en la misma red Wi-Fi.

### 1. En la PC

1. Descarga `Frequency-Setup-…-x64.exe` desde [Releases](../../releases/latest).
2. Ábrelo y acepta el permiso de administrador. Si aparece "Windows protegió su PC", es porque el instalador aún no tiene firma digital de pago: elige **Más información** y luego **Ejecutar de todas formas**.
3. Acepta instalar VB-CABLE, el micrófono virtual que usan los demás programas.
4. Reinicia la PC si el instalador lo pide.
5. Marca tu red como privada: **Configuración > Red e Internet > propiedades de tu red > Red privada**. En una red pública, Windows bloquea la conexión y el teléfono no encontrará la PC.

### 2. En el teléfono

1. Descarga `Frequency-….apk` desde [Releases](../../releases/latest) y ábrelo.
2. Android pedirá permiso para instalar apps de esa fuente. Acéptalo.

### 3. Conéctalos

1. Abre Frequency en la PC. Verás un código QR.
2. En el teléfono, toca **Escanear código** y apunta a la pantalla.

Solo se hace una vez. Después se reconectan sin código.

### 4. Úsalo

En Discord, OBS, Zoom o el programa que uses, elige **Frequency** como micrófono. Según el programa, el nombre aparece como «VB-Audio Virtual Cable (Frequency)».

En Discord, apaga la supresión de ruido y el control automático de ganancia: Frequency ya hace las dos cosas, y juntas pueden cortar la voz.

El instalador le pone ese nombre. Si todavía aparece como **CABLE Output**, es el mismo micrófono: abre **Ajustes** en la PC y pulsa **Mostrar como «Frequency»**. Ahí mismo puedes restaurar el original, y al desinstalar Frequency se restaura solo.

## Si algo no funciona

| Problema | Solución |
|---|---|
| El teléfono no encuentra la PC | En Windows: Configuración > Red e Internet > propiedades de tu Wi-Fi > **Red privada**. Revisa que no usas la red de invitados ni una VPN. |
| Dejé de oír el sonido de la PC | VB-CABLE puede quedar como altavoz predeterminado. Vuelve a elegir tus altavoces en la configuración de sonido. |
| No aparece Frequency ni CABLE Output | Reinicia la PC. |
| Un programa dejó de usar el micrófono tras cambiarle el nombre | Vuelve a elegirlo en ese programa. |
| Se corta la voz | En Ajustes de la PC, elige la opción de conexión más estable. Una red de 5 GHz también ayuda. |
| Hay ruido de fondo | Activa **Reducir ruido de fondo** en la PC. |

## Calidad y privacidad

- Audio sin comprimir: 48 kHz, 16 bits, mono.
- Corrección de la diferencia entre los relojes del teléfono y la PC, para evitar cortes con el tiempo.
- Supresión de ruido con una red neuronal (DeepFilterNet3), que quita también el teclado. Se procesa en tu PC.
- Sonido de estudio: iguala tu volumen, quita graves molestos y da claridad.
- Cambiador de voz con doce efectos y, si las descargas, cuatro voces con IA en español e inglés. Se procesa en tu PC y no usa la tarjeta gráfica.
- El audio va cifrado con el protocolo [Noise](https://noiseprotocol.org/), y solo se conectan los teléfonos que vinculaste con el QR.
- Todo ocurre en tu red local. No hay servidores, cuentas, anuncios ni telemetría. Solo se conecta a internet, a GitHub, si pides descargar las voces con IA.

## Compilar

Necesitas Rust estable, Visual Studio Build Tools con C++, Node.js, JDK 21, `cargo-ndk`, y el SDK (plataforma 36) y NDK de Android. Indica dónde están las herramientas con la variable `FREQUENCY_DEVTOOLS` (consulta [`scripts/env.ps1`](scripts/env.ps1)).

```powershell
cargo test --workspace
.\scripts\build-windows.ps1
.\scripts\build-android.ps1
```

El diseño técnico está en [`docs/ARCHITECTURE.md`](docs/ARCHITECTURE.md) y la guía de marca en [`design/BRAND.md`](design/BRAND.md).

## Créditos y licencia

Frequency usa la [licencia MIT](LICENSE).

El instalador incluye **[VB-CABLE](https://www.vb-cable.com)**, de VB-Audio Software. VB-CABLE es *donationware* y todas las contribuciones son bienvenidas. No forma parte del código de Frequency ni de su licencia, y su nombre sigue visible entre paréntesis en el micrófono. Para usarlo en empresas o instituciones, consulta [sus condiciones](https://vb-audio.com/Services/licensing.htm).

Las voces con IA usan [Beatrice 2](https://huggingface.co/fierce-cats/beatrice-trainer) (MIT). Son mezclas de muchos hablantes de [LibriTTS-R](https://www.openslr.org/141/) (CC BY 4.0), así que no imitan a nadie. No las uses para engañar a otras personas.

La tipografía es Archivo, con licencia [OFL](design/fonts/OFL.txt).

---

## English

**Use your Android phone as a microphone for your Windows PC, over Wi-Fi.** Free, open source, no ads, no accounts.

You need 64-bit Windows 10 or 11, a phone with Android 8 or later, and both on the same Wi-Fi network.

1. **PC:** download `Frequency-Setup-…-x64.exe` from [Releases](../../releases/latest) and run it. The installer is not code-signed yet, so Windows may warn you: choose **More info**, then **Run anyway**. Accept installing VB-CABLE and restart if asked. Then mark your network as **Private** in **Settings > Network & internet**, or Windows will block the phone.
2. **Phone:** download `Frequency-….apk` from [Releases](../../releases/latest), open it and allow the installation.
3. **Connect:** open Frequency on the PC and scan its QR code with the phone app. You only do this once.
4. **Use it:** choose **Frequency** as the microphone in Discord, OBS, Zoom or any other program (some show it as “VB-Audio Virtual Cable (Frequency)”). In Discord, turn off noise suppression and automatic gain control, because Frequency already does both. If it still reads **CABLE Output**, it is the same microphone: choose **Show as “Frequency”** in the PC app's Settings to rename it. You can restore the original name there, and uninstalling Frequency restores it too.

**The phone can't find the PC?** Mark your Wi-Fi as a **Private network** in Windows settings, and check that you are not on a guest network or a VPN. **No sound from your speakers after installing?** Choose your speakers again in the Windows sound settings.

Audio is uncompressed (48 kHz, 16-bit, mono) and encrypted with the [Noise](https://noiseprotocol.org/) protocol. It never leaves your local network.

It also has a voice changer: twelve effects, and four optional AI voices for Spanish and English that run on your PC without a graphics card. They use [Beatrice 2](https://huggingface.co/fierce-cats/beatrice-trainer) (MIT) and are blends of many speakers from [LibriTTS-R](https://www.openslr.org/141/) (CC BY 4.0), so they imitate nobody. Do not use them to deceive people.

Frequency is under the [MIT license](LICENSE). The installer includes **[VB-CABLE](https://www.vb-cable.com)** by VB-Audio Software. VB-CABLE is donationware, all participations are welcome, and it has [its own terms](https://vb-audio.com/Services/licensing.htm).
