// The emulator's functions (`web/src/lib.rs`), with text and pictures
// passed as JavaScript has them.

export class Emulator {
  #calls;

  constructor(calls) {
    this.#calls = calls;
  }

  /** The emulator, its machines' files being `files`. */
  static async create(wasm, files) {
    const { instance } = await WebAssembly.instantiate(wasm, files.imports);
    files.attach(instance.exports.memory);
    instance.exports._initialize();
    return new Emulator(instance.exports);
  }

  #bytes(length) {
    const at = this.#calls.exchange(length);
    return new Uint8Array(this.#calls.memory.buffer, at, length);
  }

  #give(text) {
    const bytes = new TextEncoder().encode(text);
    this.#bytes(bytes.length).set(bytes);
    return bytes.length;
  }

  #take(length) {
    return length === 0 ? "" : new TextDecoder().decode(this.#bytes(length));
  }

  #lines(length) {
    return this.#take(length).split("\n").filter(Boolean);
  }

  /** Nothing for length 0, else the error is thrown. */
  #check(length) {
    if (length > 0) throw new Error(this.#take(length));
  }

  files(config) {
    return this.#lines(this.#calls.files(this.#give(config)));
  }

  warnings(config) {
    return this.#lines(this.#calls.warnings(this.#give(config)));
  }

  start(config) {
    this.#check(this.#calls.start(this.#give(config)));
  }

  run() {
    return this.#calls.run();
  }

  now() {
    return this.#calls.now();
  }

  /** The picture if it has changed, else null. Good until the next call. */
  picture() {
    const size = this.#calls.picture();
    if (size === 0) return null;
    const [width, height] = [size >>> 16, size & 0xffff];
    const bytes = this.#bytes(width * height * 4);
    return new ImageData(new Uint8ClampedArray(bytes.buffer, bytes.byteOffset, bytes.length), width, height);
  }

  limit(speed) {
    this.#check(this.#calls.limit(this.#give(speed)));
  }

  key(code, down) {
    return this.#calls.key(this.#give(code), down) !== 0;
  }

  press(code, command) {
    this.#calls.press(this.#give(code), command);
  }

  type(text) {
    return this.#take(this.#calls.type_text(this.#give(text)));
  }

  mouseMove(dx, dy) {
    this.#calls.mouse_move(dx, dy);
  }

  mousePath(dx, dy) {
    this.#calls.mouse_path(dx, dy);
  }

  mouseButton(button, down) {
    this.#calls.mouse_button(button, down);
  }

  insertFloppy(drive, path) {
    this.#check(this.#calls.insert_floppy(drive, this.#give(path)));
  }

  ejectFloppy(drive) {
    this.#check(this.#calls.eject_floppy(drive));
  }

  floppyFile(drive) {
    return this.#take(this.#calls.floppy_file(drive));
  }

  save() {
    this.#check(this.#calls.save());
  }

  reset() {
    this.#calls.reset();
  }

  beeper() {
    return this.#calls.beeper();
  }

  halted() {
    return this.#take(this.#calls.halted());
  }

  terminalOutput() {
    return this.#take(this.#calls.terminal_output());
  }

  terminalInput(text) {
    this.#calls.terminal_input(this.#give(text));
  }
}
