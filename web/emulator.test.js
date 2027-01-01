// The built emulator (scripts/package-web.sh), without a browser.

import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { test } from "node:test";
import { Emulator } from "./emulator.js";
import { Files } from "./files.js";
import { unzip } from "./machine.js";

globalThis.ImageData ??= class {
  constructor(data, width, height) {
    Object.assign(this, { data, width, height });
  }
};

const built = (name) => new Uint8Array(readFileSync(new URL(`../target/web/${name}`, import.meta.url)));
const CONFIG = "/machine/a.cfg";

async function machine(config) {
  const files = new Files();
  for (const [name, bytes] of await unzip(built("roms.zip"))) files.put(name, bytes);
  files.put(CONFIG, new TextEncoder().encode(config));
  return { files, emulator: await Emulator.create(built("dunnock.wasm"), files) };
}

function run(emulator, seconds) {
  for (const end = emulator.now() + seconds * 1000; emulator.now() < end; ) emulator.run();
}

test("the example's configuration is a 6085's and names its disk", async () => {
  const { emulator } = await machine(readFileSync(new URL("example/6085/6085.cfg", import.meta.url), "utf8"));
  assert.deepEqual(emulator.files(CONFIG), ["/machine/6085.rd"]);
  assert.match(emulator.warnings(CONFIG).join(), /no network/);
});

test("a 6085 draws its boot icons and takes keys, mouse and floppies", async () => {
  const { emulator, files } = await machine("[machine]\ntype = 6085\n");
  emulator.start(CONFIG);
  emulator.limit("unlimited");
  run(emulator, 15);
  const picture = emulator.picture();
  assert.ok(picture.width > 800 && picture.height > 600);
  assert.ok(new Set(new Uint32Array(picture.data.slice().buffer)).size > 1, "a blank picture");
  assert.ok(emulator.key("KeyA", true));
  emulator.key("KeyA", false);
  assert.ok(!emulator.key("NoSuchKey", true));
  emulator.press("KeyC", true);
  emulator.mousePath(40, -40);
  assert.equal(emulator.type("a€"), "€");

  files.put("/floppies/a.img", new Uint8Array(368640));
  emulator.insertFloppy(0, "/floppies/a.img");
  run(emulator, 4);
  assert.equal(emulator.floppyFile(0), "/floppies/a.img");
  emulator.ejectFloppy(0);
  assert.equal(emulator.floppyFile(0), "");
  files.put("/floppies/b.img", new Uint8Array(5));
  assert.throws(() => emulator.insertFloppy(0, "/floppies/b.img"), /floppy image/);
});

test("a machine whose disk can't be read says so and does not start", async () => {
  const { emulator, files } = await machine("[machine]\ntype = alto\n[disks]\nrigid = bad.rd\n");
  files.put("/machine/bad.rd", new Uint8Array(5));
  assert.throws(() => emulator.start(CONFIG), (error) => error.message.length > 0);
  assert.throws(() => emulator.limit("fast"), /not a speed/);
});
