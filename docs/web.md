# Dunnock in a web page

A page shows a machine you prepared with one line. It has a play button; pressing it downloads the machine and starts it. There is no other interface: a click gives the machine the mouse and keyboard, Esc releases them.

```html
<script type="module" src="dunnock/dunnock.js"></script>
<dunnock-machine src="star/star.zip"></dunnock-machine>
```

## Put a machine on a page

1. Build the files with `scripts/package-web.sh` (needs `rustup target add wasm32-wasip1` and `zip`), and copy the folder `target/web` to your web server.
2. Prepare the machine in Dunnock until it starts as visitors should find it. Use paths inside the machine's folder for its disks.
3. Put the machine's folder on the web server, in either form:
   - a ZIP file of the folder, with one `.cfg` in it. Mostly empty disks become small: a 65 MB Star disk is 3 MB.
   - the `.cfg` with its disks beside it, if visitors should be able to replace one.
4. Name that file in `src`.

Any web server that serves files will do, without special headers. A page opened from a disk (`file://`) does not work; to try one, run `python3 -m http.server` in the folder. A machine on another site needs that site to allow it (CORS).

To embed a machine where only an iframe is possible, use `embed.html`:

```html
<iframe src="dunnock/embed.html?machine=star/star.zip" width="1024" height="808" allow="fullscreen"></iframe>
```

`example/` is a page with a 6085 and plain HTML controls. It has no disk: put a 6085's as `example/6085/6085.rd`, or choose one on the page.

Only publish ROMs, disks and software you may publish.

## What works

- Every machine Dunnock has: type, memory, disks, floppies, clock and the other settings come from its configuration.
- The Ethernet has a time server on it and nothing else, if the configuration names a network. ViewPoint, XWS and Star need it to start. File, mail and print services are not there.
- What the machine prints itself arrives as a PDF (the `print` event).
- Each start is from the files on the web server. What a visitor changes is gone with the page, unless the page keeps it (`file`).
- Serial lines to other programs, the NetHub, the host's Ethernet adapter, the scanner and the second display are not available.

ViewPoint 2.0 takes about ten minutes of the machine's time to start, part of it waiting for servers that are not there. `speed_limit = unlimited` under `[machine]` shortens that, and makes everything after it fast too; a page can instead call `limitSpeed` when it likes. Star takes about two minutes, an Alto ten seconds.

## Keys

Keys are where Dunnock has them ([Keys](advanced-usage.md#keys)). Esc is the browser's while the mouse is captured. Pressed again after that, it is the machine's STOP. In full screen it is STOP at once where the browser allows it (Chrome and Edge, not in an iframe), and holding it leaves.

## Controls of your own

`<dunnock-machine>` is an HTML element with these methods. Those that answer return a promise, rejected with a message to show if it fails.

| Method | |
|---|---|
| `start({ files })` | Download and start. `files` replaces files of the machine's folder: `{ "6085.rd": file }` |
| `stop()`, `reset()` | Power off; restart |
| `pause()`, `resume()` | |
| `insertFloppy(file, { drive, name })` | IMD, DMK or raw image from a file picker or a download; `drive` is 0 or 1 |
| `ejectFloppy(drive)` | |
| `floppy(drive)` | The floppy as it is now, as a `File`; null if there is none |
| `file(name)` | A file of the machine's folder as it is now, such as its disk |
| `key(code, down)`, `press(code)` | A key, by its [code](https://developer.mozilla.org/docs/Web/API/KeyboardEvent/code) |
| `type(text)` | Returns the characters the keyboard lacks |
| `typeAtTerminal(text)` | For a server with a terminal |
| `moveMouse(dx, dy)`, `mouseButton(button, down)` | Button 0 is left, 1 middle, 2 right |
| `capture()`, `release()`, `fullscreen()` | |
| `limitSpeed("150%")` | Or `"unlimited"` |

Properties: `state` (`off`, `loading`, `running`, `paused`, `failed`), `speed` (1 is the real machine's), `captured`, `volume` (0 to 1), `canvas`.

| Event | `detail` |
|---|---|
| `statechange` | `state` |
| `progress` | `loaded`, `total` in bytes |
| `started` | |
| `error` | `message`: why it did not start, or ended |
| `warning` | `message`: what the configuration asks for and the page can't give |
| `capturechange` | `captured` |
| `speed` | `speed`, once a second |
| `size` | `width`, `height` of the screen |
| `print` | `name`, `pdf` (a `Blob`) |
| `terminal` | `text` the machine wrote to its terminal |
| `halted` | `message` of a machine that stopped itself |

A floppy drive:

```html
<input type="file" id="floppy">
<script>
  floppy.onchange = () => document.querySelector("dunnock-machine").insertFloppy(floppy.files[0]);
</script>
```

Your own play button goes into the element, with the slot `play`. CSS reaches the parts `screen`, `play`, `progress` and `message`:

```html
<dunnock-machine src="star/star.zip"><img slot="play" src="star.jpg" alt="Start the Star"></dunnock-machine>
<style>dunnock-machine { width: 800px } dunnock-machine::part(screen) { border: 1px solid }</style>
```

## How it is built

The emulator is the same code as the desktop program, compiled for WASI (`web/src/lib.rs`), which runs on one thread in a Web Worker (`web/worker.js`). `web/files.js` is its file system, in memory; `web/machine.js` fills it. Tests: `node --test 'web/*.test.js'` after the build.
