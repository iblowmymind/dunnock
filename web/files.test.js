import assert from "node:assert/strict";
import { test } from "node:test";
import { deflateRawSync } from "node:zlib";
import { Files } from "./files.js";
import { load, unzip } from "./machine.js";

const bytes = (text) => new TextEncoder().encode(text);
const text = (data) => new TextDecoder().decode(data);

/** A ZIP file of the files, packed unless `method` is 0. */
function zip(files, { method = 8 } = {}) {
  const [parts, directory] = [[], []];
  let at = 0;
  for (const [name, contents] of Object.entries(files)) {
    const data = method === 8 ? deflateRawSync(bytes(contents)) : Buffer.from(contents);
    const local = Buffer.alloc(30);
    local.writeUInt32LE(0x04034b50, 0);
    local.writeUInt16LE(name.length, 26);
    const entry = Buffer.alloc(46);
    entry.writeUInt32LE(0x02014b50, 0);
    entry.writeUInt16LE(method, 10);
    entry.writeUInt32LE(data.length, 20);
    entry.writeUInt32LE(contents.length, 24);
    entry.writeUInt16LE(name.length, 28);
    entry.writeUInt32LE(at, 42);
    parts.push(local, Buffer.from(name), data);
    directory.push(entry, Buffer.from(name));
    at += 30 + name.length + data.length;
  }
  const end = Buffer.alloc(22);
  end.writeUInt32LE(0x06054b50, 0);
  end.writeUInt16LE(Object.keys(files).length, 10);
  end.writeUInt32LE(at, 16);
  return new Uint8Array(Buffer.concat([...parts, ...directory, end]));
}

/** Serve the files from http://museum/ for `f`. */
async function served(files, f) {
  const before = globalThis.fetch;
  const asked = [];
  globalThis.fetch = async (url) => {
    const path = new URL(url).pathname.slice(1);
    asked.push(path);
    return path in files ? new Response(files[path]) : new Response("", { status: 404, statusText: "Not Found" });
  };
  try {
    return [await f(), asked];
  } finally {
    globalThis.fetch = before;
  }
}

/** An emulator whose configuration needs the files. */
const needing = (...names) => Promise.resolve({ files: (config) => names.map((name) => (name.startsWith("/") ? name : config.replace(/[^/]*$/, name))) });

test("a zip file's files come out whole, packed or not", async () => {
  for (const method of [0, 8]) {
    const files = await unzip(zip({ "star/star.cfg": "[machine]", "star/a.rd": "disk".repeat(99), "__MACOSX/x": "no" }, { method }));
    assert.deepEqual(files.map(([name, data]) => [name, text(data)]), [["star/star.cfg", "[machine]"], ["star/a.rd", "disk".repeat(99)]]);
  }
});

test("a damaged zip file is refused, never a hang or half a machine", async () => {
  const whole = zip({ "a.cfg": "x".repeat(500) });
  await assert.rejects(unzip(whole.subarray(0, 60)), /damaged/);
  for (let at = 0; at < whole.length; at++) {
    const bad = whole.slice();
    bad[at] ^= 0xff;
    await unzip(bad).catch((error) => assert.match(error.message, /damaged/));
  }
});

test("a configuration's disks are downloaded from beside it", async () => {
  const files = new Files();
  const [machine, asked] = await served({ "m/a.cfg": "[machine]", "m/disks/a%20b.rd": "disk" }, () => load("http://museum/m/a.cfg", [], files, needing("disks/a b.rd"), () => {}));
  assert.deepEqual(machine, { config: "/machine/a.cfg", folder: "/machine/" });
  assert.deepEqual(asked, ["m/a.cfg", "m/disks/a%20b.rd"]);
  assert.equal(text(files.get("/machine/disks/a b.rd")), "disk");
});

test("a file the page gives is not downloaded", async () => {
  const files = new Files();
  const [, asked] = await served({ "a.cfg": "[machine]" }, () => load("http://museum/a.cfg", [["a.rd", bytes("mine")]], files, needing("a.rd"), () => {}));
  assert.deepEqual(asked, ["a.cfg"]);
  assert.equal(text(files.get("/machine/a.rd")), "mine");
});

test("a machine in one zip file needs nothing else", async () => {
  const files = new Files();
  const [machine, asked] = await served({ "a.zip": zip({ "star/a.cfg": "[machine]", "star/a.rd": "disk" }) }, () => load("http://museum/a.zip", [], files, needing("a.rd"), () => {}));
  assert.deepEqual(machine, { config: "/machine/star/a.cfg", folder: "/machine/star/" });
  assert.deepEqual(asked, ["a.zip"]);
});

test("what is missing is named", async () => {
  const tried = (files, url, ...needed) => served(files, () => load(url, [], new Files(), needing(...needed), () => {}));
  await assert.rejects(tried({}, "http://museum/a.cfg"), /a\.cfg could not be downloaded: 404/);
  await assert.rejects(tried({ "a.cfg": "x" }, "http://museum/a.cfg", "a.rd"), /a\.rd could not be downloaded: 404/);
  await assert.rejects(tried({ "a.cfg": "x" }, "http://museum/a.cfg", "/home/me/a.rd"), /not in the machine's folder/);
  await assert.rejects(tried({ "a.zip": zip({ "a.cfg": "x" }) }, "http://museum/a.zip", "a.rd"), /a\.rd, which the configuration names, is not in/);
  await assert.rejects(tried({ "a.zip": zip({ "a.rd": "x" }) }, "http://museum/a.zip"), /no configuration file/);
  await assert.rejects(tried({ "a.zip": zip({ "a.cfg": "x", "b.cfg": "x" }) }, "http://museum/a.zip"), /more than one/);
});

test("the emulator reads, writes and grows a file as on a disk", () => {
  const files = new Files();
  const memory = new WebAssembly.Memory({ initial: 1 });
  files.attach(memory);
  files.put("/machine/a.rd", bytes("0123456789"));
  const wasi = files.imports.wasi_snapshot_preview1;
  const view = new DataView(memory.buffer);
  const put = (at, data) => new Uint8Array(memory.buffer, at, data.length).set(data);
  const vector = (at, length) => [at, length].forEach((value, i) => view.setUint32(64 + 4 * i, value, true));
  put(0, bytes("machine/../machine/a.rd"));
  assert.equal(wasi.path_open(3, 0, 0, 23, 0, 0n, 0n, 0, 80), 0);
  const fd = view.getUint32(80, true);
  assert.equal(wasi.fd_seek(fd, -2n, 2, 88), 0);
  put(200, bytes("abcd"));
  vector(200, 4);
  assert.equal(wasi.fd_write(fd, 64, 1, 80), 0);
  assert.equal(text(files.get("/machine/a.rd")), "01234567abcd");
  assert.equal(wasi.fd_seek(fd, 6n, 0, 88), 0);
  vector(300, 50);
  assert.equal(wasi.fd_read(fd, 64, 1, 80), 0);
  assert.equal(view.getUint32(80, true), 6);
  assert.equal(text(new Uint8Array(memory.buffer, 300, 6)), "67abcd");
  assert.equal(wasi.path_open(3, 0, 0, 5, 0, 0n, 0n, 0, 80), 44, "no such file");
});
