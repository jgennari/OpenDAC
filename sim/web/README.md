# OpenDAC website and browser simulator

The static OpenDAC homepage wraps the existing WebAssembly simulator for the
FiiO SNOWSKY Echo Nano. The simulator starts on Home with **Player** highlighted
and can run the audio tools without a device. The site uses local assets and
contains no analytics, trackers, or third-party scripts.

## Build and preview

Install the Rust WebAssembly target and run from the repository root.

```sh
rustup target add wasm32-unknown-unknown
./scripts/web.sh
python3 -m http.server 8000 --bind 127.0.0.1 --directory target/web
```

Open [localhost:8000](http://localhost:8000/). The build uses the wasm-bindgen
CLI version pinned in `sim/Cargo.toml` and installs it under
`target/wasm-bindgen-cli/` when needed.

Serve the contents of `target/web/` over HTTP with the `.wasm` MIME type
`application/wasm`. Keep the trailing slash in the page URL. Asset URLs are
relative, so the same output also works at a subpath.

## Use the simulator

Tap or click the wheel to select, drag it vertically to turn, and hold it to go
back. Focus the simulator to use arrow keys to turn, Enter to select, Esc to go
back, Space to play or stop, brackets to go to the previous or next setting, and
R to rotate the panel. Scroll over the wheel to turn it with a mouse.

Use **Choose music folder** and open **Player** to browse local files. The
simulator reads selected files in the browser without uploading them. Playback
depends on browser support for the audio format. See the [simulator guide](../README.md)
for the available audio tools and desktop features.

## Run Nano firmware

1. Expand **Nano firmware & virtual SD** below the simulator.
2. If the site offers a tagged release, its version appears under **Firmware
   version** and is selected when the picker is empty. You can also select
   **Import firmware** and choose one or more local images. The emulator accepts
   supported Nano builds as ARM ELF files, Nano slot images such as
   `menu.candidate`, or raw Nano RX binaries. Imports are limited to 32 MiB per
   image.
3. Choose an image under **Firmware version** and select **Run firmware**.
   The simulator toolbar shows the active mode and the firmware section
   reports load and runtime errors. Focus the canvas to use its controls.
   Firmware audio starts muted. Use the panel's Play control or Space to
   enable it while the canvas is focused.
4. Use **Restart** to reboot the running image, or choose another version and
   select **Run firmware** to start it. **Return to simulator** restores the
   regular OpenDAC browser simulator and keeps imported versions available.

To load music in Nano firmware mode, choose up to 64 MiB of local WAV, MP3 or
FLAC files under **Virtual SD card**. **Choose audio files** puts your selection
at the card root. **Choose audio folder** preserves subfolders and skips other
file formats. Each selection replaces the virtual card, and **Clear virtual SD**
empties it. Either action reboots running firmware so it can detect the change.
The regular simulator still uses **Choose music folder**.

The regular simulator starts on every page load. Firmware runs when you select
**Run firmware**. Firmware and virtual SD files stay in memory for the current
tab, with no uploads or hardware flashing. Reload the page to discard local
imports and return to the regular simulator.

Local builds start with an empty firmware picker and make no requests for
release firmware. For a site with a tagged firmware release, CI replaces the
`<!-- RELEASE_FIRMWARE -->` marker with an `opendac-firmware` meta tag carrying
the version and serves `firmware/latest.json` and `firmware/player.bin` alongside
the page. The browser checks the manifest version against the page and verifies
the binary size and SHA-256 before adding it to the picker. This check requires
Web Crypto, available over HTTPS and on localhost. Download or verification
errors appear below the firmware panel, and local imports remain available.

The panel embeds [Liberation Sans Bold 2.1.5](https://github.com/liberationfonts/liberation-fonts/releases/tag/2.1.5)
under the [SIL Open Font License](fonts/LICENSE).
