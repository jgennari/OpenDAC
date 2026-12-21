import { readFileSync, realpathSync } from "node:fs";
import { pathToFileURL } from "node:url";

export function releaseNotes(changelog, version) {
  const lines = changelog.split(/\r?\n/);
  const heading = `## ${version}`;
  let start;
  let end;
  let fence;

  for (const [index, line] of lines.entries()) {
    const marker = line.match(/^ {0,3}(`{3,}|~{3,})(.*)$/);
    if (fence) {
      if (marker && marker[1].startsWith(fence) && !marker[2].trim()) {
        fence = undefined;
      }
      continue;
    }
    if (marker && (marker[1][0] === "~" || !marker[2].includes("`"))) {
      fence = marker[1];
      continue;
    }

    if (line === heading) {
      if (start !== undefined) throw new Error(`Duplicate heading "${heading}" in CHANGELOG.md.`);
      start = index + 1;
    } else if (start !== undefined && end === undefined && /^ {0,3}##(?:[ \t]|$)/.test(line)) {
      end = index;
    }
  }

  if (start === undefined) throw new Error(`Missing heading "${heading}" in CHANGELOG.md.`);
  const body = lines.slice(start, end).join("\n");
  if (!body.trim()) throw new Error(`Blank body for "${heading}" in CHANGELOG.md.`);
  return body.replace(/^(?:[ \t]*\n)+|(?:\n[ \t]*)+$/g, "");
}

if (process.argv[1] && import.meta.url === pathToFileURL(realpathSync(process.argv[1])).href) {
  try {
    const [version] = process.argv.slice(2);
    if (process.argv.length !== 3 || !/^v[0-9]+\.[0-9]+\.[0-9]+$/.test(version)) {
      throw new Error("Expected one version as vMAJOR.MINOR.PATCH.");
    }
    const changelog = readFileSync(new URL("../CHANGELOG.md", import.meta.url), "utf8");
    process.stdout.write(`${releaseNotes(changelog, version)}\n`);
  } catch (error) {
    console.error(`release-notes: ${error.message}`);
    process.exitCode = 1;
  }
}
