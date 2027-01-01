// One machine, run on a thread of its own so that the page stays free. It
// needs no SharedArrayBuffer, and so no special headers from the web server:
// the page (`dunnock.js`) and the worker send each other messages.

import { Emulator } from "./emulator.js";
import { Files } from "./files.js";
import { download, load, unzip } from "./machine.js";

const PRINTS = "/prints/";
const FLOPPIES = "/floppies/";
/** The display is looked at this often, in milliseconds. */
const FRAME = 1000 / 60;
const SECOND = 1000;

let files;
let emulator;
let folder;
let context;
let running = false;
/** A turn of `run` is on its way. */
let due = false;
let sound = 0;
let halted = "";
let drawn = 0;
/** When the speed was last told, and the machine's own time then. */
let told = { at: 0, machine: 0 };
/** What the emulator last wrote to its terminal: after a crash, why. */
let said = "";

const tell = (type, detail = {}, transfer = []) => postMessage({ type, detail }, transfer);

// A timer waits 4 ms or more; a message comes at once.
const soon = new MessageChannel();
soon.port1.onmessage = () => turn();

function wake() {
  if (!running || due) return;
  due = true;
  soon.port2.postMessage(0);
}

function crash(error) {
  running = false;
  tell("sound", { hz: 0 });
  tell("error", { message: error instanceof WebAssembly.RuntimeError ? `The emulation failed: ${said || error.message}` : error.message });
}

function turn() {
  due = false;
  if (!running) return;
  let wait;
  try {
    wait = emulator.run();
    report();
  } catch (error) {
    crash(error);
    return;
  }
  due = true;
  if (wait > 0) setTimeout(turn, wait);
  else soon.port2.postMessage(0);
}

/** Tell the page what has changed on the machine. */
function report() {
  const now = performance.now();
  if (now - drawn >= FRAME) {
    drawn = now;
    draw();
  }
  const hz = emulator.beeper();
  if (hz !== sound) tell("sound", { hz: (sound = hz) });
  if (now - told.at >= SECOND) {
    const machine = emulator.now();
    tell("speed", { speed: (machine - told.machine) / (now - told.at) });
    told = { at: now, machine };
    const text = emulator.terminalOutput();
    if (text) tell("terminal", { text });
    const message = emulator.halted();
    if (message !== halted && (halted = message)) tell("halted", { message });
  }
}

function draw() {
  const picture = emulator.picture();
  if (!picture) return;
  const { canvas } = context;
  if (canvas.width !== picture.width || canvas.height !== picture.height) {
    canvas.width = picture.width;
    canvas.height = picture.height;
    tell("size", { width: picture.width, height: picture.height });
  }
  context.putImageData(picture, 0, 0);
}

function printed(path) {
  const name = `/${path}`;
  if (!name.startsWith(PRINTS)) return;
  const pdf = files.get(name);
  files.remove(name);
  tell("print", { name: name.slice(PRINTS.length), pdf }, [pdf.buffer]);
}

/** Download the emulator and the machine at `url`, and power it on. */
async function start({ url, given, canvas }) {
  context = canvas.getContext("2d", { alpha: false });
  let [loaded, total] = [0, 0];
  const progress = (bytes, length) => {
    loaded += bytes;
    total += length;
    tell("progress", { loaded, total });
  };
  const own = (name) => download(new URL(name, import.meta.url).href, progress);
  files = new Files({
    environment: { XDG_DESKTOP_DIR: PRINTS },
    said: (line) => {
      said = line;
      console.info(line);
    },
    written: printed,
  });
  const ready = own("dunnock.wasm").then((wasm) => Emulator.create(wasm, files));
  const roms = own("roms.zip")
    .then(unzip)
    .then((all) => all.forEach(([name, bytes]) => files.put(name, bytes)));
  const [machine] = await Promise.all([load(url, given, files, ready, progress), roms]);
  emulator = await ready;
  folder = machine.folder;
  emulator.warnings(machine.config).forEach((message) => tell("warning", { message }));
  emulator.start(machine.config);
  draw();
  tell("started");
  actions.resume();
}

/** What the page asks for, by name; what one returns is its answer. */
const actions = {
  start,
  pause() {
    running = false;
    tell("sound", { hz: (sound = 0) });
  },
  resume() {
    told = { at: performance.now(), machine: emulator.now() };
    running = true;
    wake();
  },
  reset: () => emulator.reset(),
  limit: (speed) => emulator.limit(speed),
  key: ({ code, down }) => emulator.key(code, down),
  press: ({ code, command }) => emulator.press(code, command),
  type: (text) => emulator.type(text),
  terminal: (text) => emulator.terminalInput(text),
  mouseMove: ({ dx, dy }) => emulator.mouseMove(dx, dy),
  mousePath: ({ dx, dy }) => emulator.mousePath(dx, dy),
  mouseButton: ({ button, down }) => emulator.mouseButton(button, down),
  insertFloppy({ drive, name, bytes }) {
    const path = `${FLOPPIES}${drive}/${name.replaceAll("/", "_")}`;
    files.put(path, bytes);
    emulator.insertFloppy(drive, path);
  },
  ejectFloppy: (drive) => emulator.ejectFloppy(drive),
  /** The floppy in the drive as the guest has left it, or null. */
  floppy(drive) {
    emulator.save();
    const path = emulator.floppyFile(drive);
    return path ? { name: path.split("/").pop(), bytes: files.get(path) } : null;
  },
  /** A file of the machine's folder as the guest has left it. */
  file(name) {
    emulator.save();
    const bytes = files.get(folder + name);
    if (!bytes) throw new Error(`The machine has no file ${name}`);
    return bytes;
  },
};

onmessage = async ({ data: { id, action, argument } }) => {
  try {
    const result = await actions[action](argument);
    postMessage({ id, result });
  } catch (error) {
    if (error instanceof WebAssembly.RuntimeError) crash(error);
    postMessage({ id, error: error.message });
  }
};
