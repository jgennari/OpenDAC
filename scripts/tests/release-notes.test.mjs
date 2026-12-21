import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { test } from "node:test";
import { fileURLToPath } from "node:url";
import { releaseNotes } from "../release-notes.mjs";

const version = "v0.3.1";
const heading = `## ${version}`;
const script = fileURLToPath(new URL("../release-notes.mjs", import.meta.url));

test("extracts the exact release heading, preserving Markdown and nested headings", () => {
  const body = "### Changes\n\n- First change.  \n  Continued here.";
  const changelog = [
    "# Changelog", "## Unreleased", "Pending.", "## v0.3.10", "Other release.",
    heading, "", body, "", "  ## Older versions", "Earlier release.",
  ].join("\n").replaceAll("\n", "\r\n");

  assert.equal(releaseNotes(changelog, version), body);
});

test("extracts the last section and ignores headings inside code fences", () => {
  const body = "~~~md\n## v0.3.1\n## Old\n~~~~\n\nA change.";
  assert.equal(releaseNotes(`${heading}\n\n${body}\n`, version), body);
});

test("rejects missing, blank, and duplicate sections", () => {
  assert.throws(() => releaseNotes(`## [${version}]\nChange.`, version), /Missing heading/);
  assert.throws(() => releaseNotes(`${heading}\n \t\n## Other\nChange.`, version), /Blank body/);
  assert.throws(
    () => releaseNotes(`${heading}\nA change.\n## Other\nOther change.\n${heading}\nMore.`, version),
    /Duplicate heading/,
  );
});

test("the CLI rejects malformed versions and argument counts without writing a body", () => {
  for (const args of [[], ["0.3.1"], ["v0.3"], ["v0.3.1-rc.1"], ["v0.3.1\n"], [version, version]]) {
    const result = spawnSync(process.execPath, [script, ...args], { encoding: "utf8" });
    assert.equal(result.status, 1, JSON.stringify(args));
    assert.equal(result.stdout, "");
    assert.match(result.stderr, /Expected one version as vMAJOR\.MINOR\.PATCH/);
  }
});
