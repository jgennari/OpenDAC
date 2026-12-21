# OpenDAC agent guide

## Threave subagents

Use Threave for subagents. Delegate coding to **GPT-6.2-Sol**. The parent agent owns planning, review, integration and final verification. Give each coding agent a specific feature, acceptance criteria and a worktree.

```sh
"$THREAVE_BIN" run --agent codex --model gpt-6.2-sol \
  --cwd "$worktree" --title "$feature" --prompt-file "$task" --detach --json
```

Track the returned run ID with `runs wait` and `runs report`. Review the diff and test results before integrating. When work is completed and committed, archive the subagent using the CLI.

## Feature tracking

Use [ROADMAP.md](ROADMAP.md) for priorities and open work. Update it when a feature lands. Keep entries short and link detailed evidence in `docs/`. Distinguish simulator results, digital hardware checks and measured analog output.

## Developer documentation

Keep [README.md](README.md) current for developers. When adding a feature, explain how to build, use and test it, including platform or hardware limits. Link longer procedures from the README.

## Git workflow

- Use a separate branch and Git worktree for each concurrent feature. Start with `git worktree add -b <branch> <path> <base>`. Threave children share the parent workspace unless given their own `--cwd`.
- Test each feature and commit it separately with its tests and documentation. Stage only related files. Preserve unrelated changes.
- Review and test the integrated result. Reserve version tags for releases.

### Verification

Run targeted `cargo test` commands during development and `./scripts/check.sh` for the host suite. Documentation-only edits need link and diff checks, with no artifact rebuild.

## Build and deploy

Run from the repository root before handoff. Choose one build.

- `./scripts/build-dist.sh` for changes to shipped artifacts.
- `./scripts/build-dist.sh --verify` for firmware, build recipes, linker or memory layout, playback or IRQ changes, and before any release or bench use.

The build atomically replaces `target/dist/`. Never copy files into it manually. Check `target/dist/manifest.json` for the commit, dirty state, checksums, verification status and skipped private checks. A failed build leaves the previous bundle in place. See the [build map](docs/build-map.md#local-build-output).

For physical installs, follow the [bench deployment](docs/deploy.md) and [recovery](docs/recovery.md) procedures. Keep the 192 KiB hardware ELF, candidate and replay receipt private. The public 152 KiB player is for Virtual Nano only.

## GitHub releases

When asked to release, create a fresh annotated `vMAJOR.MINOR.PATCH` tag on the reviewed, verified commit already on GitHub. Push that tag explicitly.

```sh
git tag -a "$version" -m "OpenDAC $version" "$commit"
git push origin "refs/tags/$version"
```

The [release workflow](.github/workflows/release.yml) runs CI, publishes the three desktop archives and Virtual Nano player with checksums, and deploys OpenDAC.io. Verify the [release assets and live player](docs/releases.md#tagged-player-and-website). If deployment fails after publication, rerun failed jobs and leave the tag in place.
