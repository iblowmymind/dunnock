# Dunnock in a web page

```html
<script type="module" src="dunnock/dunnock.js"></script>
<dunnock-machine src="star/star.zip"></dunnock-machine>
```

The play button downloads the machine and starts it. A click captures the mouse and keyboard, Esc releases them.

## Embedding a machine

1. Download `dunnock-<version>-web.zip` from the [Releases](https://github.com/iblowmymind/dunnock/releases) page, unpack it and copy its `dunnock` folder to your web server.
2. Set the machine up in Dunnock, with its disks in its own folder.
3. Put a ZIP of that folder on the web server and name it in `src`. A `.cfg` with its disks beside it works too.

`example/` is a 6085 with HTML controls. It needs a disk, `example/6085/6085.rd`.

Pages have to come from a web server, not `file://`. For an iframe, use `dunnock/embed.html?machine=star/star.zip`.

To build the ZIP yourself, run `scripts/package-web.sh` (needs `rustup target add wasm32-wasip1` and `zip`).

## Limits

- Every visit starts from the files on the server. Changes are lost unless the page saves them with `file()`.
- The network has only a time server. ViewPoint, XWS and Star need it: set the machine's network to anything but none.
- No NetHub, host Ethernet, serial connections, scanner or second display.
- ViewPoint 2.0 takes about ten minutes to start at the real speed. `speed_limit = unlimited` under `[machine]` shortens it.

## Keys

The same as in [Dunnock](advanced-usage.md#keys). STOP is Esc, pressed once more after it released the mouse.

## Your own controls

Methods return promises.

| Method | |
|---|---|
| `start({ files })` | `files` replaces files of the machine: `{ "6085.rd": file }` |
| `stop()`, `reset()`, `pause()`, `resume()` | |
| `insertFloppy(file, { drive })`, `ejectFloppy(drive)` | IMD, DMK or raw; drive 0 or 1 |
| `floppy(drive)`, `file(name)` | The floppy or disk as it is now, a `File` |
| `press(code)`, `key(code, down)` | [`KeyboardEvent.code`](https://developer.mozilla.org/docs/Web/API/KeyboardEvent/code) |
| `type(text)`, `typeAtTerminal(text)` | |
| `moveMouse(dx, dy)`, `mouseButton(button, down)` | 0 left, 1 middle, 2 right |
| `capture()`, `release()`, `fullscreen()` | |
| `limitSpeed("150%")` | or `"unlimited"` |

| Property | |
|---|---|
| `state` | `off`, `loading`, `running`, `paused`, `failed` |
| `speed` | 1 is the real speed |
| `volume` | 0 to 1 |
| `captured`, `canvas` | |

| Event | `detail` |
|---|---|
| `statechange` | `state` |
| `progress` | `loaded`, `total` |
| `started` | |
| `error`, `warning`, `halted` | `message` |
| `capturechange` | `captured` |
| `speed` | `speed` |
| `size` | `width`, `height` |
| `print` | `name`, `pdf` |
| `terminal` | `text` |

Slot `play` replaces the play button. CSS parts: `screen`, `play`, `progress`, `message`.
