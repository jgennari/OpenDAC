import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { test } from "node:test";
import { fileURLToPath } from "node:url";

const wrapper = fileURLToPath(new URL("./player-rustc.sh", import.meta.url));
const thumb = ["--target", "thumbv7m-none-eabi"];
function invoke(args) {
  return spawnSync(wrapper, ["printf", "%s\\n", ...args], { encoding: "utf8" });
}

test("pinned player keeps Cargo filenames and scopes metadata to Thumb workspace crates", () => {
  for (const crate of ["player", "opendac", "opendac_board", "opendac_peq_kernel", "build_script_build"]) {
    for (const target of [thumb, []]) {
      const args = ["--crate-name", crate, ...target, "-C", "metadata=host",
        "-C", "extra-filename=-abcdef", "--out-dir", "path with spaces"];
      const result = invoke(args);
      assert.equal(result.status, 0, result.stderr);
      if (target === thumb && crate !== "build_script_build") {
        args[args.indexOf("metadata=host")] = "metadata=opendac-player";
      }
      assert.equal(result.stdout, args.join("\n") + "\n");
    }
  }
});

test("pinned player detects changes to Cargo metadata arguments", () => {
  const result = invoke([...thumb, "--crate-name", "player"]);
  assert.equal(result.status, 1);
  assert.match(result.stderr, /Missing Cargo metadata/);
});
