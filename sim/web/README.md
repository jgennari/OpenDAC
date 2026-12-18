# OpenDAC website and browser simulator

The static OpenDAC homepage wraps the existing WebAssembly simulator for the
FiiO SNOWSKY Echo Nano. The simulator starts on Home with **Music** highlighted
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

Use **Choose music folder** and open **Music** to browse local files. The
simulator reads selected files in the browser without uploading them. Playback
depends on browser support for the audio format. See the [simulator guide](../README.md)
for the available audio tools and desktop features.

The panel embeds [Liberation Sans Bold 2.1.5](https://github.com/liberationfonts/liberation-fonts/releases/tag/2.1.5)
under the [SIL Open Font License](fonts/LICENSE).
