# Documentation cleanup in v0.3.1

Use the [documentation index](README.md) to find the six topic directories. The build map, deployment guide, recovery guide, release guide and [cleanup plan](cleanup.md) retain their original paths. Retired installer and replay commands live with their evidence in [pinned deployment](history/pinned-deploy.md) and [earlier player checks](history/native-player-checks.md). References to saved local logs are recorded as paths.

Run `node scripts/check-doc-links.mjs` from the repository root after staging new pages and assets. The offline check scans tracked Markdown for local links, images and reference destinations, verifies case against tracked paths, and checks Markdown heading and explicit HTML anchors. It skips fenced examples and external URLs. Paths written as ordinary text, non-Markdown fragments and private fixtures are outside its scope.

Validation for this change consisted of a complete local link scan, Git diff checks and a shell syntax check of the screenshot and coverage scripts whose paths changed. The check uses no firmware artifacts or bench data.
