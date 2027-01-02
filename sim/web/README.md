# OpenDAC browser emulator

Run firmware for the FiiO SNOWSKY Echo Nano in your browser. The release site
boots its latest bundled firmware when you open the page. Local builds wait
for you to import an image.

## Build and preview

Install the Rust WebAssembly target and Node.js, then run from the repository root.

```sh
rustup target add wasm32-unknown-unknown
./scripts/web.sh
npx --yes http-server target/web -p 8000 -a 127.0.0.1
```

Open [localhost:8000](http://localhost:8000/). The build uses the wasm-bindgen
CLI version pinned in `sim/Cargo.toml` and installs it under
`target/wasm-bindgen-cli/` when needed.

Serve the contents of `target/web/` over HTTP with the `.wasm` MIME type
`application/wasm`. Keep the trailing slash in the page URL. Asset URLs are
relative, so the same output also works at a subpath.

## Use the emulator

Click the wheel to select, drag or scroll it to turn, and hold it to go back.
Scrolling over the red wheel moves the menu immediately. Scroll elsewhere to move the page. Press **R** to swap sides.
Open **Keyboard controls** in the bottom toolbar for shortcuts. Focus the
emulator before using them.
Press Play to enable emulated audio.

Drop a local RKnanoFW `.IMG` in the Firmware section for [experimental third-party emulation](../../docs/simulator/virtual-nano.md#third-party-nano-images). The installer always uses the verified website release.

Use **Firmware** below the emulator to import an ARM ELF, Nano slot image such
as `player.bin` or `menu.candidate`, a legacy ODP1 player, or a raw Nano RX
binary up to 32 MiB. Select an image and
choose **Run**, or use **Restart** to reboot the active image.

Use **Virtual SD card** to add up to 64 MiB of WAV, MP3 or FLAC files. **Choose
audio files** puts files at the card root. **Choose audio folder** keeps
subfolders and skips other formats. Importing or clearing the card replaces it
and reboots the active firmware. Firmware and audio imports stay in the current
tab and are discarded on reload.

Run `./scripts/web-smoke.sh` after building to check desktop and touch layouts,
keyboard help, and emulator startup in Chromium.

CI marks release pages with the `opendac-firmware` meta tag and serves
`firmware/latest.json` and `firmware/player.bin` alongside them. The browser
checks the manifest version, the exact 11 MiB size, and SHA-256. The emulator
validates the canonical RKnanoFW primary player slot and the full companion
against its resident checksum before booting. Verification
uses Web Crypto over HTTPS or on localhost. If the release fails to load,
import a local image from the firmware panel.

The panel embeds [Liberation Sans Bold 2.1.5](https://github.com/liberationfonts/liberation-fonts/releases/tag/2.1.5)
under the [SIL Open Font License](fonts/LICENSE).

## Website installer

Only a verified website release enables **Install on Nano**. See [first install and restore](../../docs/deploy.md#website-first-install-and-restore). Run `node --test scripts/tests/{rockusb,slots}.test.mjs` from the repository root for the transport and transaction tests. The release browser smoke test supplies an in-memory USB device and a synthetic stock image. It never opens physical USB hardware.
