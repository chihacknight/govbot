// `npm test`: the About lines on Home (src/aboutVersions.ts).
import { test } from "node:test";
import assert from "node:assert/strict";
import { aboutLines } from "../src/aboutVersions.ts";

const v = (o) => ({ app: "0.2.19", bundled_cli: "0.2.19", installed_cli: "0.2.19", installed_exists: true, installed_path: "~/.govbot/bin/govbot", installed_is_ours: true, ...o });

test("the app's own copy is just named", () => {
  assert.deepEqual(aboutLines(v({})), ["Govbot 0.2.19", "govbot command: 0.2.19, from this app"]);
});

test("the same number installed separately is not called the app's own", () => {
  const [, l] = aboutLines(v({ installed_is_ours: false, installed_cli: "0.2.19-nightly.202612051200.abc1234" }));
  assert.doesNotMatch(l, /from this app/);
  assert.match(l, /same version as this app, installed separately/);
});

test("a command that exists but won't say its version", () => {
  assert.match(aboutLines(v({ installed_cli: null, installed_is_ours: false }))[1], /version unknown/);
});

test("someone else's newer or equal-numbered command is kept and said so", () => {
  const [, l] = aboutLines(v({ installed_is_ours: false, installed_cli: "0.2.21" }));
  assert.match(l, /0\.2\.21 at ~\/\.govbot\/bin\/govbot, yours, not changed \(this app has 0\.2\.19\)/);
});

test("an older one that isn't ours is said to be updated by the app", () => {
  const [, l] = aboutLines(v({ installed_is_ours: false, installed_cli: "0.2.17" }));
  assert.match(l, /older than this app's 0\.2\.19; the app updates it on the next start/);
});

test("nothing installed yet, and nothing found", () => {
  assert.match(aboutLines(v({ installed_cli: null, installed_exists: false }))[1], /in the app, not installed yet/);
  assert.equal(aboutLines(v({ installed_cli: null, installed_exists: false, bundled_cli: null }))[1], "govbot command: not found");
});
