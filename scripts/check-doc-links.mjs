import { execFileSync } from "node:child_process";
import { existsSync, readFileSync } from "node:fs";
import { posix as path } from "node:path";

process.chdir(execFileSync("git", ["rev-parse", "--show-toplevel"], { encoding: "utf8" }).trim());
const tracked = execFileSync("git", ["ls-files", "-z"], { encoding: "utf8" })
  .split("\0").filter(file => file && existsSync(file));
const paths = new Set(tracked);
for (const file of tracked) {
  for (let parent = path.dirname(file); !paths.has(parent); parent = path.dirname(parent)) {
    paths.add(parent);
    if (parent === ".") break;
  }
}

const documents = new Map();
let checked = 0;
let errors = 0;

for (const file of tracked.filter(file => /\.md$/i.test(file))) {
  const lines = readFileSync(file, "utf8").split(/\r?\n/);
  const anchors = new Set();
  const links = [];
  let fence;
  for (let index = 0; index < lines.length; index++) {
    const line = lines[index];
    const marker = line.match(/^ {0,3}(`{3,}|~{3,})(.*)$/);
    if (fence) {
      if (marker && marker[1][0] === fence[0] && marker[1].length >= fence.length && !marker[2].trim()) {
        fence = undefined;
      }
      continue;
    }
    if (marker) {
      fence = marker[1];
      continue;
    }

    // Local pages use GitHub heading anchors and inline Markdown destinations.
    const atx = line.match(/^ {0,3}#{1,6}\s+(.+?)(?:\s+#+)?\s*$/);
    const setext = /^ {0,3}(?:=+|-+)\s*$/.test(lines[index + 1] ?? "") && line.trim();
    if (atx || setext) {
      const label = atx?.[1] ?? line.trim();
      const slug = label.replace(/!?\[([^\]]+)\]\([^)]+\)/g, "$1")
        .replace(/<[^>]+>/g, "").toLowerCase()
        .replace(/[^\p{L}\p{M}\p{N}_ -]/gu, "").replaceAll(" ", "-");
      let anchor = slug;
      for (let suffix = 1; anchors.has(anchor); suffix++) anchor = `${slug}-${suffix}`;
      anchors.add(anchor);
    }
    for (const match of line.matchAll(/<(?:a|[^\s>]+)\s+[^>]*?\b(?:id|name)=["']([^"']+)["']/g)) {
      anchors.add(match[1]);
    }

    for (const link of line.matchAll(/\]\(\s*(<[^>]+>|(?:[^\s()]|\([^()]*\))+)|^ {0,3}\[[^\]]+\]:\s*(<[^>]+>|\S+)|\b(?:href|src)=["']([^"']+)["']/g)) {
      links.push({ line: index + 1, url: (link[1] ?? link[2] ?? link[3]).replace(/^<|>$/g, "") });
    }
  }
  documents.set(file, { anchors, links });
}

for (const [file, { links }] of documents) {
  for (const { line, url } of links) {
    if (/^(?:[a-z][a-z0-9+.-]*:|\/\/)/i.test(url)) continue;
    checked++;
    const [pathname, fragment = ""] = url.split(/#(.*)/s);
    let problem;
    try {
      const destination = pathname
        ? path.normalize(pathname.startsWith("/")
          ? decodeURIComponent(pathname.slice(1))
          : path.join(path.dirname(file), decodeURIComponent(pathname)))
        : file;
      const anchor = decodeURIComponent(fragment);
      const page = documents.get(destination);
      if (!paths.has(destination.replace(/\/$/, ""))) {
        problem = "missing tracked path or mismatched case";
      } else if (anchor && page && !page.anchors.has(anchor)) {
        problem = "missing Markdown anchor";
      }
    } catch (error) {
      if (!(error instanceof URIError)) throw error;
      problem = "invalid URL encoding";
    }
    if (problem) {
      console.error(`${file}:${line}: ${url} (${problem})`);
      errors++;
    }
  }
}
console.log(`Checked ${checked} local links in ${documents.size} Markdown files (${errors} errors).`);
process.exitCode = Number(errors > 0);
