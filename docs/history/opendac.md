# OpenDAC rename and hosting

OpenDAC is the project. OpenDAC Live is the USB connection. The hardware remains the FiiO SNOWSKY Echo Nano. The public site runs the Rust emulator locally in the browser. Tagged builds include the emulator player binary. The site does not distribute a flash installer.

## Compatibility

- Ship the updated host tools before installing renamed firmware. The native emulator and deployment tools recognize both exact USB pairs, `EchoLab / EchoLab Live` and `OpenDAC / OpenDAC Live`. WebHID exposes the product string, so the browser checks the two product names alongside the HID identifiers. Older hosts may reject the renamed device.
- The OLED title and Home checksum change. Keep the USB IDs, report format, command tokens, loader procedure, stock backup, golden image and captured evidence unchanged. Retain historical measurements under their original names.
- The project repository is [jgennari/OpenDAC](https://github.com/jgennari/OpenDAC). Keep Cargo crate names, CLI names, generated WASM imports, and access rules stable. The rename does not grant a source license. The macOS bundle becomes `OpenDAC.app` with identifier `io.opendac.sim`. Existing copies of EchoLab.app remain separate. The app saves new WAV exports in `~/Music/OpenDAC` and leaves existing EchoLab exports in place.
- Check the new build offline with the [hardware IRQ recipe](../firmware/hardware-player-build.md). For a physical migration follow [deployment verification](pinned-deploy.md), including both slot reads, Live identity and Loader return. An offline result does not establish a physical migration.

## Publish the browser emulator

Both commands check the emulator notices against the locked dependency graph before building. After dependency changes, run `cargo run --offline --locked --quiet -p echolab-xtask -- third-party-notices` and review [the notices](../../THIRD_PARTY_NOTICES.md), including the source links for dependencies. The generator needs network access for some upstream licenses. The site footer links to the generated text.

The Nano player uses a separate MP3 decoder. Any future distribution of the integrated firmware needs to include the [Apache 2.0 license](../../board/vendor/pvmp3/LICENSE) and [OpenCore attributions and change notices](../../board/vendor/pvmp3/NOTICE). Review the full image separately before release.

Install the [web prerequisites](../../sim/web/README.md), Node, npm and Wrangler 4. Run `wrangler whoami` to verify the account that owns the active zone. Keep credentials outside the repository.

```sh
./scripts/opendac-site.sh check
./scripts/opendac-site.sh deploy
```

The script rebuilds the emulator, stages only the public assets and font license, and runs the browser tests. The default check performs a Wrangler dry run. Deployment uses Cloudflare Workers Static Assets and the [custom domain](https://developers.cloudflare.com/workers/configuration/routing/custom-domains/) in wrangler.jsonc. It also enables [the public workers.dev URL](https://opendac.gennari-industries.workers.dev/) for independent reachability checks. For normal production updates, use the [tagged release workflow](../releases.md). Manual deployment from this script replaces the site with a development build without bundled firmware.

Verify domain delegation, TLS, the Home panel, keyboard input, and the WASM response type on the public hostname. An active Cloudflare zone alone does not prove delegation. Use `wrangler deployments list` to identify a previous working version and `wrangler rollback VERSION_ID` to restore it. DNS changes are separate.
