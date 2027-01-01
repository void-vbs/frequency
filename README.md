<p align="center"><img src="design/readme-banner.svg" alt="Frequency: tu teléfono Android como micrófono de Windows" width="100%"></p>

# Frequency

**Usa tu teléfono Android como micrófono de tu PC con Windows o Linux, por Wi-Fi.** Gratis, de código abierto, sin anuncios y sin cuentas.

[English below](#english)

> **Prototipo.** La versión para Windows se probó con un teléfono y una tableta reales, en una sola PC. La de Linux es nueva y se probó con un teléfono real en CachyOS. Las dos usan la misma app para Android. Si algo falla, cuéntalo en [Issues](../../issues).

## Instalación rápida

Necesitas Windows 10 u 11 de 64 bits, o [Linux](#en-linux), un teléfono con Android 8 o posterior, y los dos en la misma red Wi-Fi.

### 1. En la PC con Windows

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

## En Linux

Descarga un archivo de [Releases](../../releases/latest). Son para procesadores x86 de 64 bits:

| Archivo | Para quién |
|---|---|
| `Frequency-…-x86_64.AppImage` | Cualquier distribución con glibc 2.35 o posterior (de 2022 en adelante). Trae todo lo que necesita |
| `Frequency-…-amd64.deb` | Ubuntu 22.04, Debian 12, Linux Mint 21, y posteriores |
| `Frequency-…-linux-x86_64.tar.gz` | Solo el programa, para quien prefiere ponerlo a mano. Necesita WebKitGTK 4.1, libayatana-appindicator y libpulse |

El AppImage necesita permiso para ejecutarse: clic derecho, **Propiedades**, **Permitir ejecutar como programa**. Los pasos del teléfono son los mismos que en Windows.

- **No hay que instalar ningún micrófono virtual.** Frequency crea uno llamado **Frequency** mientras está abierto, con PipeWire o PulseAudio, sin permisos de administrador. Solo lleva tu voz: la música y los demás sonidos de la PC no entran en él. La excepción es el canal de graves de un sonido envolvente 5.1, y solo si la PC no tiene otra salida de sonido.
- **Cortafuegos:** si usas `ufw` o `firewalld`, la pantalla del código te ofrece permitir la conexión. Solo abre el puerto 47800 UDP, y solo para redes privadas. Para quitar después las reglas de `ufw`, búscalas por el comentario `Frequency` en `sudo ufw status numbered`. En `firewalld`, míralas con `sudo firewall-cmd --list-rich-rules`.
- **Bandeja del sistema:** al cerrar la ventana, Frequency sigue en la bandeja. Si tu escritorio no tiene bandeja, como GNOME sin extensiones, cerrar la ventana cierra el programa. Minimízala para seguir hablando.
- **Hyprland, Sway, i3 y parecidos:** la ventana flota y la mueves arrastrando cualquier parte vacía. Para que se acomode junto a las demás, apaga **Ventana flotante** en Ajustes.
- **La clave de esta PC** se guarda en `~/.local/share/io.github.frequencymic`, en un archivo que solo tu usuario puede leer. No va cifrada, así que no compartas esa carpeta.

## Si algo no funciona

| Problema | Solución |
|---|---|
| El teléfono no encuentra la PC | En Linux, permite la conexión en tu cortafuegos. En Windows: Configuración > Red e Internet > propiedades de tu Wi-Fi > **Red privada**. Revisa que no usas la red de invitados ni una VPN. |
| Dejé de oír el sonido de la PC | VB-CABLE puede quedar como altavoz predeterminado. Vuelve a elegir tus altavoces en la configuración de sonido. |
| No aparece Frequency ni CABLE Output | Reinicia la PC. |
| Un programa dejó de usar el micrófono tras cambiarle el nombre | Vuelve a elegirlo en ese programa. |
| Se corta la voz | Actualiza Frequency en la PC y en el teléfono. Usa la red de 5 GHz si tu router la tiene, o apaga el Bluetooth del teléfono: comparte antena con el Wi-Fi de 2,4 GHz. Si sigue, elige la opción más estable en Ajustes de la PC. |
| Hay ruido de fondo | Activa **Reducir ruido de fondo** en la PC. |

## Calidad y privacidad

- Audio a 48 kHz con [Opus](https://opus-codec.org/) a 128 kbit/s. Usa la tercera parte de la red que el audio sin comprimir, y se corta mucho menos.
- Corrección de la diferencia entre los relojes del teléfono y la PC, para evitar cortes con el tiempo.
- Supresión de ruido con una red neuronal (DeepFilterNet3), que quita también el teclado. Se procesa en tu PC.
- Sonido de estudio: iguala tu volumen, quita graves molestos y da claridad.
- Cambiador de voz con doce efectos. Se procesa en tu PC.
- El audio va cifrado con el protocolo [Noise](https://noiseprotocol.org/), y solo se conectan los teléfonos que vinculaste con el QR.
- Todo ocurre en tu red local. No hay servidores, cuentas, anuncios ni telemetría.

## Compilar

Necesitas Rust estable, Visual Studio Build Tools con C++, Node.js, JDK 21, `cargo-ndk`, y el SDK (plataforma 36) y NDK de Android. Indica dónde están las herramientas con la variable `FREQUENCY_DEVTOOLS` (consulta [`scripts/env.ps1`](scripts/env.ps1)).

```powershell
cargo test --workspace
.\scripts\build-windows.ps1
.\scripts\build-android.ps1
```

El diseño técnico está en [`docs/ARCHITECTURE.md`](docs/ARCHITECTURE.md) y la guía de marca en [`design/BRAND.md`](design/BRAND.md).

En Linux, con las bibliotecas que indica [`scripts/build-linux.sh`](scripts/build-linux.sh):

```bash
cargo test --workspace
./scripts/build-linux.sh
```

## Créditos y licencia

Frequency usa la [licencia MIT](LICENSE). Hecho con [Claude](https://claude.com).

El instalador para Windows incluye **[VB-CABLE](https://www.vb-cable.com)**, de VB-Audio Software. VB-CABLE es *donationware* y todas las contribuciones son bienvenidas. No forma parte del código de Frequency ni de su licencia, y su nombre sigue visible en el micrófono. Para usarlo en empresas o instituciones, consulta [sus condiciones](https://vb-audio.com/Services/licensing.htm).

La tipografía es Archivo, con licencia [OFL](design/fonts/OFL.txt). El códec es [Opus](https://opus-codec.org/license/), de Xiph.Org y otros, con licencia BSD.

---

## English

**Use your Android phone as a microphone for your Windows or Linux PC, over Wi-Fi.** Free, open source, no ads, no accounts.

You need 64-bit Windows 10 or 11, or [Linux](#on-linux), a phone with Android 8 or later, and both on the same Wi-Fi network.

1. **PC:** download `Frequency-Setup-…-x64.exe` from [Releases](../../releases/latest) and run it. The installer is not code-signed yet, so Windows may warn you: choose **More info**, then **Run anyway**. Accept installing VB-CABLE and restart if asked. Then mark your network as **Private** in **Settings > Network & internet**, or Windows will block the phone.
2. **Phone:** download `Frequency-….apk` from [Releases](../../releases/latest), open it and allow the installation.
3. **Connect:** open Frequency on the PC and scan its QR code with the phone app. You only do this once.
4. **Use it:** choose **Frequency** as the microphone in Discord, OBS, Zoom or any other program (some show it as “VB-Audio Virtual Cable (Frequency)”). In Discord, turn off noise suppression and automatic gain control, because Frequency already does both. If it still reads **CABLE Output**, it is the same microphone: choose **Show as “Frequency”** in the PC app's Settings to rename it. You can restore the original name there, and uninstalling Frequency restores it too.

**The phone can't find the PC?** Mark your Wi-Fi as a **Private network** in Windows settings, and check that you are not on a guest network or a VPN. **No sound from your speakers after installing?** Choose your speakers again in the Windows sound settings.

### On Linux

Download a file from [Releases](../../releases/latest), for 64-bit x86 processors: the **AppImage** works on any distribution with glibc 2.35 or later (2022 onwards) and brings everything it needs; the **.deb** is for Ubuntu 22.04, Debian 12, Linux Mint 21 and later; the **.tar.gz** has only the program and needs WebKitGTK 4.1, libayatana-appindicator and libpulse. The AppImage needs permission to run: right click, **Properties**, **Executable as program**. On the phone, the steps are the same.

- **There is no virtual cable to install.** Frequency makes a microphone called **Frequency** while it is open, with PipeWire or PulseAudio and no administrator rights. It carries only your voice: music and other sounds of the PC stay out of it. The exception is the bass channel of 5.1 surround sound, and only if the PC has no other sound output.
- **Firewall:** with `ufw` or `firewalld`, the code's screen offers to let the phone in. It opens only UDP port 47800, and only to private networks.
- **Tray:** closing the window leaves Frequency in the system tray. On a desktop without one, such as GNOME without extensions, closing the window quits; minimise it to keep talking.
- **Hyprland, Sway, i3 and the like:** the window floats, and you move it by dragging any empty part. To have it arranged with the others, turn off **Floating window** in Settings.
- **This PC's key** is in `~/.local/share/io.github.frequencymic`, in a file that only your user can read. It is not encrypted, so do not share that folder.

Audio is 48 kHz [Opus](https://opus-codec.org/) at 128 kbit/s, encrypted with the [Noise](https://noiseprotocol.org/) protocol. It never leaves your local network.

It also removes background noise, typing included, evens your volume and has a voice changer with twelve effects.

Built with [Claude](https://claude.com).

Frequency is under the [MIT license](LICENSE). The Windows installer includes **[VB-CABLE](https://www.vb-cable.com)** by VB-Audio Software. VB-CABLE is donationware, all participations are welcome, and it has [its own terms](https://vb-audio.com/Services/licensing.htm).
