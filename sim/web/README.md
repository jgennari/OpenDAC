# EchoLab in the browser

Install the Rust WebAssembly target and build from the repository root.

```sh
rustup target add wasm32-unknown-unknown
./scripts/web.sh
python3 -m http.server 8000 --directory target/web
```

Open `http://localhost:8000/`. The build uses the wasm-bindgen CLI version
pinned in `sim/Cargo.toml` and installs that version under
`target/wasm-bindgen-cli/` when needed.

Serve the contents of `target/web/` over HTTP with the `.wasm` MIME type
`application/wasm`. All URLs are relative, so the same output can be served at a
subpath such as `/tools/echolab/`. Keep the trailing slash in the page URL.
Localhost or HTTPS is required for browser WebHID access.

Click the simulator to focus it. Use the arrow keys to turn the wheel, Enter to
select, Esc to go back, Space to play or stop, and R to rotate the panel. The
wheel also responds to pointer drag and scrolling. Choose a music folder with
the toolbar button and select Music in the simulator menu. Files stay in the
browser. In a browser with WebHID, open Target and choose EchoLab Nano to request
device access. The browser build omits the bootloader and local WAV file export.

The panel embeds [Liberation Sans Bold 2.1.5](https://github.com/liberationfonts/liberation-fonts/releases/tag/2.1.5)
under the [SIL Open Font License](fonts/LICENSE).
