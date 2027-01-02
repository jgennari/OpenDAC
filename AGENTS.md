# OpenDAC agent guide

## Threave subagents

Use Threave for subagents. Delegate bounded coding tasks to a smaller, faster model tier within the parent session's provider and model family (mid/fast coding tier for implementation; flash/mini tier for documentation or mechanical cleanup), reserving stronger models for planning, review, integration and complex debugging. Discover exact model IDs with `"$THREAVE_BIN" agents options <provider>` or the harness model catalog rather than guessing names. The parent agent owns planning, review, integration and final verification. Give each coding agent a specific feature, acceptance criteria and a worktree.

```sh
"$THREAVE_BIN" run --agent "$agent" --model "$model" \
  --cwd "$worktree" --title "$feature" --prompt-file "$task" --detach --json
```

Omit `--agent` and `--model` to inherit the parent session's defaults, or override `--model` to select a lighter tier in the same family. Track the returned run ID with `runs wait` and `runs report`. Review the diff and test results before integrating. When work is completed and committed, archive the subagent using the CLI.

## Feature tracking

Use [GitHub Issues](https://github.com/jgennari/OpenDAC/issues) for active work and [Milestones](https://github.com/jgennari/OpenDAC/milestones) for scope and priorities. Search existing issues and [Discussions](https://github.com/jgennari/OpenDAC/discussions) before proposing new work. Use Ideas for proposals and Q&A for support. Link agreed work to an issue with acceptance checks. Use the existing labels, including `qualification`, `needs-hardware` and `needs-equipment` where applicable.

Reference the issue in the PR. After integration, record the commit and test evidence on the issue and close it only when the acceptance checks pass. Keep detailed procedures and results in `docs/` and shipped changes in [CHANGELOG.md](CHANGELOG.md). Distinguish simulator results, digital hardware checks and measured analog output. Keep open measurement work in Issues across releases.

## Developer documentation

Keep [README.md](README.md) current for developers. When adding a feature, explain how to build, use and test it, including platform or hardware limits. Link longer procedures from the README.

## Git workflow

- Use a separate branch and Git worktree for each concurrent release (`release/v#.#.#`). Start with `git worktree add -b <branch> <path> <base>`. Threave children share the parent workspace unless given their own `--cwd`.
- Test each feature and commit it separately with its tests and documentation. Stage only related files. Preserve unrelated changes.
- Review and test the integrated result. Reserve version tags for releases.

### Verification

Run targeted `cargo test` commands during development and `./scripts/check.sh` for the host suite. Documentation-only edits need link and diff checks, with no artifact rebuild.

### Firmware memory planning

Read the [memory planning guide](docs/development/110-kernel.md) and [current map](docs/firmware/memory-map.md) before changing player features. Measure the base and candidate with the same toolchain and record per-region costs, stack workloads and affected deadlines. Report the limiting region when a gate fails or a planned change will exceed it. Keep the 4 KiB low RX growth reserve separate from the proof page. Never count padding, unqualified banks or simulator-only windows as available player memory. Run `./scripts/slot-overlay.sh` against a built standard slot for changes to the overlay tests, storage mapping or packaging.

### Physical Nano diagnostics

Follow the [player diagnostics guide](docs/verification/player-qualification.md) for supervised USB Control capture, offline replay and report interpretation. Confirm the audio jack is empty, close other HID clients and connect one Nano. From the repository root run `./scripts/qualify.sh --device nano --suite player --seconds 60`. Tell the operator when sampling starts. Have them play a track and stop before the window closes. Leave the Nano idle for the final stack query.

Keep the printed report directory private. Record the installed firmware separately. A pass on older firmware can omit PRF1 timing counters. Treat missing measurements as unavailable and keep physical observations separate from simulator replay.

## Build and deploy

Run from the repository root before handoff. Choose one build.

- `./scripts/build-dist.sh` for changes to shipped artifacts.
- `./scripts/build-dist.sh --verify` for firmware, build recipes, linker or memory layout, playback or IRQ changes, and before any release or bench use.

The build atomically replaces `target/dist/`. Never copy files into it manually. Check `target/dist/manifest.json` for the commit, dirty state, checksums, verification status and skipped private checks. A failed build leaves the previous bundle in place. See the [build map](docs/build-map.md#local-build-output).

For physical installs, follow the [bench deployment](docs/deploy.md) and [recovery](docs/recovery.md) procedures. Use the same verified standard 11 MiB slot for Virtual Nano and Echo Nano HW 1.0.0. Keep gain builds, backups, Loader references and replay receipts private. Never install historical ODP1 images on hardware.

## GitHub releases

All releases happen from the `main` branch. When a feature is ready to ship, merge that feature into `main`.

Before every release, review changes since the previous tag and update [CHANGELOG.md](CHANGELOG.md). Move the relevant Unreleased items into one `## vMAJOR.MINOR.PATCH` section matching the new tag. Describe user-visible changes and migration steps. [Preview the notes](docs/releases.md#release-notes), commit the changelog and push the release commit to GitHub before tagging.

Create a fresh annotated tag only after verifying the pushed commit. Confirm the remote branch contains that exact commit and preview the notes from its clean checkout. Push the tag explicitly.

```sh
node scripts/release-notes.mjs "$version" &&
git tag -a "$version" -m "OpenDAC $version" "$commit" &&
git push origin "refs/tags/$version"
```

The [release workflow](.github/workflows/release.yml) runs CI, publishes the tagged changelog entry, three desktop archives, player ZIP and matching standalone player binary with checksums, and deploys OpenDAC.io. Compare the direct player download, ZIP member and live player byte for byte. Confirm the GitHub Release includes the intended notes and verify the [release assets and live player](docs/releases.md#tagged-player-and-website). If deployment fails after publication, rerun failed jobs and leave the tag in place.
