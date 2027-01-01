// <dunnock-machine src="folder/machine.cfg"></dunnock-machine>
//
// A Xerox workstation in a web page: a play button, then the machine's
// screen. Everything else a page may want around it, it makes itself from
// the element's methods and events (docs/web.md).

const STYLE = `
  :host { display: inline-grid; grid-template: minmax(0, 1fr) / minmax(0, 1fr); place-items: center; background: #000; color: #fff; max-width: 100%; }
  :host([hidden]), [hidden] { display: none !important; }
  :host > *, canvas { grid-area: 1 / 1; }
  slot { display: block; }
  canvas { display: block; box-sizing: border-box; max-width: 100%; max-height: 100%; outline: none; }
  :host(:fullscreen) canvas { width: 100%; height: 100%; object-fit: contain; }
  button { font-size: 3rem; }
  p { align-self: end; max-width: 80%; }
`;

/** The guest's STOP, and what releases the mouse. */
const STOP = "Escape";

const STOPPED = "The machine was stopped";

/** The screen's place before a machine has given its own size: the 8010's. */
const SIZE = { width: 1024, height: 808 };

async function contents(file) {
  return file instanceof Blob ? new Uint8Array(await file.arrayBuffer()) : new Uint8Array(file);
}

class DunnockMachine extends HTMLElement {
  #root = this.attachShadow({ mode: "open" });
  #canvas;
  #worker = null;
  #calls = new Map();
  #id = 0;
  #state = "off";
  #speed = 0;
  #volume = 1;
  #tone = null;
  /** The keys and mouse buttons the guest sees down. */
  #keys = new Set();
  #buttons = new Set();
  /** The mouse's way not yet sent: less than a pixel of the guest's. */
  #rest = [0, 0];

  constructor() {
    super();
    this.#root.innerHTML = `<style>${STYLE}</style><slot name="play"><button part="play" aria-label="Start">▶</button></slot><progress part="progress" hidden></progress><p part="message" role="alert" hidden></p>`;
    this.#newCanvas();
    this.#find("slot").addEventListener("click", () => this.start().catch(() => {}));
    document.addEventListener("pointerlockchange", () => this.#captureChanged());
  }

  /** "off", "loading", "running", "paused" or "failed". */
  get state() {
    return this.#state;
  }

  /** The machine's speed over the last second: 1 is the real one's. */
  get speed() {
    return this.#speed;
  }

  /** The machine's screen, for a picture of it. */
  get canvas() {
    return this.#canvas;
  }

  get captured() {
    return this.#root.pointerLockElement === this.#canvas;
  }

  /** How loud the machine's bell is, from 0 to 1. */
  get volume() {
    return this.#volume;
  }

  set volume(volume) {
    this.#volume = Math.min(Math.max(Number(volume) || 0, 0), 1);
    if (this.#tone) this.#sound(this.#tone.oscillator.frequency.value);
  }

  /**
   * Download the machine and power it on; once more, from its files as they
   * were. `files` (names of the machine's folder, each with a Blob or
   * ArrayBuffer) stand in for those on the server.
   */
  async start({ files = {} } = {}) {
    this.stop();
    this.#show("loading");
    const worker = (this.#worker = this.#newWorker());
    try {
      const source = this.getAttribute("src");
      if (!source) throw new Error("dunnock-machine has no src");
      const given = await Promise.all(Object.entries(files).map(async ([name, file]) => [name, await contents(file)]));
      if (this.#worker !== worker) throw new Error(STOPPED);
      const canvas = this.#canvas.transferControlToOffscreen();
      await this.#ask("start", { url: new URL(source, document.baseURI).href, given, canvas }, [canvas]);
    } catch (error) {
      // One stopped meanwhile has not failed.
      if (this.#worker === worker) this.#fail(error.message);
      throw error;
    }
    this.#canvas.focus({ preventScroll: true });
  }

  /** Power off. What the guest wrote is gone: see `file`. */
  stop() {
    this.#end();
    if (this.#state !== "off") this.#newCanvas();
    this.#show("off");
  }

  async pause() {
    await this.#ask("pause");
    this.#show("paused");
  }

  async resume() {
    await this.#ask("resume");
    this.#show("running");
  }

  /** Turn the machine off and on, its disks as they are. */
  reset() {
    return this.#ask("reset");
  }

  /** "100%" is the real machine's speed; "unlimited" has no limit. */
  limitSpeed(speed) {
    return this.#ask("limit", speed);
  }

  /** Put an IMD or DMK image (a File, or a Blob or ArrayBuffer and its name) into a drive. */
  async insertFloppy(file, { drive = 0, name = file.name ?? "floppy.imd" } = {}) {
    return this.#ask("insertFloppy", { drive, name, bytes: await contents(file) });
  }

  ejectFloppy(drive = 0) {
    return this.#ask("ejectFloppy", drive);
  }

  /** The floppy in a drive as the guest has left it: a File, or null. */
  async floppy(drive = 0) {
    const floppy = await this.#ask("floppy", drive);
    return floppy && new File([floppy.bytes], floppy.name);
  }

  /** A file of the machine's folder, such as its disk, as the guest has left it. */
  async file(name) {
    return new File([await this.#ask("file", name)], name.split("/").pop());
  }

  /** A key goes down or up. `code` is that of a KeyboardEvent. */
  key(code, down) {
    return this.#ask("key", { code, down });
  }

  /** Press a key and let it go. */
  press(code) {
    return this.#ask("press", { code, command: false });
  }

  /** Type a text; returns the characters this keyboard lacks. */
  type(text) {
    return this.#ask("type", text);
  }

  /** Type at the machine's terminal, if it has one (a server's console). */
  typeAtTerminal(text) {
    return this.#ask("terminal", text);
  }

  /** Move the mouse, in the guest's pixels. */
  moveMouse(dx, dy) {
    return this.#ask("mousePath", { dx: Math.trunc(dx), dy: Math.trunc(dy) });
  }

  /** A mouse button (0 left, 1 middle, 2 right) goes down or up. */
  mouseButton(button, down) {
    return this.#ask("mouseButton", { button, down });
  }

  /** Give the machine the mouse and keyboard, as a click on it does. */
  async capture() {
    if (this.#state !== "running" || this.captured) return;
    this.#canvas.focus({ preventScroll: true });
    try {
      await this.#canvas.requestPointerLock();
    } catch (error) {
      // So soon after Esc, a browser refuses: the next click does it.
      console.info(`dunnock: the mouse was not captured: ${error.message}`);
    }
  }

  release() {
    if (this.captured) document.exitPointerLock();
  }

  /** Fill the screen. Esc is then the guest's, where the browser allows it; held down, it leaves. */
  async fullscreen() {
    await this.requestFullscreen();
    await navigator.keyboard?.lock?.().catch(() => {});
  }

  disconnectedCallback() {
    // A move within the page disconnects it too, and connects it again.
    queueMicrotask(() => this.isConnected || this.stop());
  }

  #find(selector) {
    return this.#root.querySelector(selector);
  }

  /** The machine is no more; its last picture stays. */
  #end() {
    this.release();
    this.#worker?.terminate();
    this.#worker = null;
    this.#calls.forEach(({ reject }) => reject(new Error(STOPPED)));
    this.#calls.clear();
    this.#tone?.context.close();
    this.#tone = null;
    this.#keys.clear();
    this.#buttons.clear();
  }

  #newCanvas() {
    const canvas = Object.assign(document.createElement("canvas"), { ...SIZE, tabIndex: 0 });
    canvas.part = "screen";
    canvas.addEventListener("click", () => this.capture());
    canvas.addEventListener("contextmenu", (event) => event.preventDefault());
    for (const type of ["keydown", "keyup"]) canvas.addEventListener(type, (event) => this.#keyEvent(event));
    for (const type of ["mousedown", "mouseup"]) canvas.addEventListener(type, (event) => this.#buttonEvent(event));
    canvas.addEventListener("mousemove", (event) => this.#moveEvent(event));
    canvas.addEventListener("blur", () => this.#letGo());
    if (this.#canvas) this.#canvas.replaceWith(canvas);
    else this.#find("style").after(canvas);
    this.#canvas = canvas;
  }

  /** A page may take this file from another site, a worker not: it gets one that only imports it. */
  #newWorker() {
    const script = new Blob([`import ${JSON.stringify(new URL("worker.js", import.meta.url).href)};`], { type: "text/javascript" });
    const url = URL.createObjectURL(script);
    const worker = new Worker(url, { type: "module" });
    worker.onmessage = ({ data }) => this.#hear(data);
    worker.onerror = (event) => this.#fail(event.message || "The emulator could not be downloaded");
    return worker;
  }

  #ask(action, argument, transfer = []) {
    if (!this.#worker || (this.#state === "loading" && action !== "start")) return Promise.reject(new Error("The machine is not on"));
    const id = ++this.#id;
    this.#worker.postMessage({ id, action, argument }, transfer);
    return new Promise((resolve, reject) => this.#calls.set(id, { resolve, reject }));
  }

  #hear({ id, result, error, type, detail }) {
    if (id !== undefined) {
      const call = this.#calls.get(id);
      this.#calls.delete(id);
      if (error === undefined) call?.resolve(result);
      else call?.reject(new Error(error));
      return;
    }
    switch (type) {
      case "sound":
        this.#sound(detail.hz);
        return;
      case "speed":
        this.#speed = detail.speed;
        break;
      case "error":
        this.#fail(detail.message);
        return;
      case "started":
        this.#show("running");
        break;
      case "progress": {
        const bar = this.#find("progress");
        if (detail.total >= detail.loaded) Object.assign(bar, { max: detail.total, value: detail.loaded });
        else bar.removeAttribute("value");
        break;
      }
      case "warning":
        console.warn(`dunnock: ${detail.message}`);
        break;
      case "print":
        detail = { name: detail.name, pdf: new Blob([detail.pdf], { type: "application/pdf" }) };
        break;
      case "size":
      case "terminal":
      case "halted":
        break;
    }
    this.#tell(type, detail);
  }

  #tell(type, detail = {}) {
    this.dispatchEvent(new CustomEvent(type, { detail }));
  }

  #fail(message) {
    this.#end();
    this.#show("failed", message);
    this.#tell("error", { message });
  }

  #show(state, message = "") {
    const changed = state !== this.#state;
    this.#state = state;
    this.#find("slot").hidden = state !== "off" && state !== "failed";
    this.#find("progress").hidden = state !== "loading";
    const text = this.#find("p");
    text.hidden = !message;
    text.textContent = message;
    if (changed) this.#tell("statechange", { state });
  }

  /** The bell: a square wave, as the machines' own. */
  #sound(hz) {
    if (!this.#tone) {
      if (hz === 0 || this.#volume === 0) return;
      const context = new AudioContext();
      const oscillator = new OscillatorNode(context, { type: "square" });
      const gain = new GainNode(context, { gain: 0 });
      oscillator.connect(gain).connect(context.destination);
      oscillator.start();
      this.#tone = { context, oscillator, gain };
    }
    const { context, oscillator, gain } = this.#tone;
    if (hz > 0) oscillator.frequency.setValueAtTime(hz, context.currentTime);
    gain.gain.setValueAtTime(hz > 0 ? 0.15 * this.#volume : 0, context.currentTime);
  }

  #captureChanged() {
    if (!this.captured) this.#letGo();
    this.#tell("capturechange", { captured: this.captured });
  }

  /** The guest is told that what it saw held down is up: the page hears of no more. */
  #letGo() {
    if (this.#worker) {
      this.#keys.forEach((code) => this.key(code, false));
      this.#buttons.forEach((button) => this.mouseButton(button, false));
    }
    this.#keys.clear();
    this.#buttons.clear();
    this.#rest = [0, 0];
  }

  /**
   * The keyboard is the guest's while the mouse is. The Esc that releases
   * them is the browser's; pressed again, with the machine still in front,
   * it is the guest's STOP. Other keys then stay the page's, so that
   * nobody is caught in the machine.
   */
  #keyEvent(event) {
    if (this.#state !== "running") return;
    const { code } = event;
    const releases = code === STOP && this.captured && !document.fullscreenElement;
    if (releases || !(this.captured || code === STOP)) return;
    event.preventDefault();
    if (event.repeat) return;
    const down = event.type === "keydown";
    // Cmd gives the keys a laptop lacks, as in Dunnock itself. It is none
    // of the guest's, and while it is down a Mac tells of no key's release.
    if (/^(Meta|OS)/.test(code)) return;
    if (event.metaKey) {
      if (down) this.#ask("press", { code, command: true });
      return;
    }
    // A release is of a key the guest saw go down.
    if (!down && !this.#keys.has(code)) return;
    if (down) this.#keys.add(code);
    else this.#keys.delete(code);
    this.key(code, down);
  }

  #buttonEvent(event) {
    if (!this.captured) return;
    event.preventDefault();
    const down = event.type === "mousedown";
    if (!down && !this.#buttons.has(event.button)) return;
    if (down) this.#buttons.add(event.button);
    else this.#buttons.delete(event.button);
    this.mouseButton(event.button, down);
  }

  #moveEvent(event) {
    if (!this.captured) return;
    // As far on the guest's screen as on the page, whatever size it has there.
    const { width, height, clientWidth, clientHeight } = this.#canvas;
    const scale = Math.max(width / (clientWidth || width), height / (clientHeight || height));
    const way = [event.movementX, event.movementY].map((moved, axis) => moved * scale + this.#rest[axis]);
    const whole = way.map(Math.trunc);
    this.#rest = way.map((moved, axis) => moved - whole[axis]);
    if (whole.some(Boolean)) this.#ask("mouseMove", { dx: whole[0], dy: whole[1] });
  }
}

customElements.define("dunnock-machine", DunnockMachine);
