// The files of one machine, in memory, and the part of WASI through which
// the emulator reads and writes them.  Nothing leaves the page.

const ERRNO = { success: 0, badf: 8, exist: 20, inval: 28, isdir: 31, noent: 44, nosys: 52 };
const DIRECTORY = 3;
const REGULAR = 4;
const ROOT = 3;
/** Every right a file can have: nothing here is refused. */
const RIGHTS = 0x1fffffffn;

/** A path as its parts, `.` and `..` done away with. */
function normal(path) {
  const parts = [];
  for (const part of path.split("/")) {
    if (part === "..") parts.pop();
    else if (part && part !== ".") parts.push(part);
  }
  return parts.join("/");
}

class File {
  #bytes;
  size;

  constructor(bytes) {
    this.#bytes = bytes;
    this.size = bytes.length;
  }

  get bytes() {
    return this.#bytes.subarray(0, this.size);
  }

  resize(size) {
    if (size > this.#bytes.length) {
      const grown = new Uint8Array(Math.max(size, this.#bytes.length * 2));
      grown.set(this.bytes);
      this.#bytes = grown;
    } else if (size > this.size) {
      this.#bytes.fill(0, this.size, size);
    }
    this.size = size;
  }

  write(at, from) {
    if (at + from.length > this.size) this.resize(at + from.length);
    this.#bytes.set(from, at);
  }
}

export class Files {
  #files = new Map();
  #open = new Map();
  #next = ROOT + 1;
  #memory = null;
  #environment;
  #line = "";
  #said;
  #written;

  /**
   * `said` is given each line the emulator writes to its terminal, and
   * `written` the path of each new file once it is whole.
   */
  constructor({ environment = {}, said = () => {}, written = () => {} } = {}) {
    this.#environment = Object.entries(environment).map(([name, value]) => `${name}=${value}\0`);
    this.#said = said;
    this.#written = written;
  }

  put(path, bytes) {
    this.#files.set(normal(path), new File(bytes));
  }

  has(path) {
    return this.#files.has(normal(path));
  }

  /** A copy of the file's contents; undefined if there is none. */
  get(path) {
    return this.#files.get(normal(path))?.bytes.slice();
  }

  remove(path) {
    this.#files.delete(normal(path));
  }

  /** What `WebAssembly.instantiate` takes; then `attach` the module's memory. */
  get imports() {
    const given = Object.fromEntries(Object.entries(this.#wasi()).map(([name, call]) => [name, call.bind(this)]));
    // What is not here, the emulator does without (sockets).
    return { wasi_snapshot_preview1: new Proxy(given, { get: (calls, name) => calls[name] ?? (() => ERRNO.nosys) }) };
  }

  attach(memory) {
    this.#memory = memory;
  }

  get #view() {
    return new DataView(this.#memory.buffer);
  }

  #bytes(at, length) {
    return new Uint8Array(this.#memory.buffer, at, length);
  }

  #path(at, length) {
    return normal(new TextDecoder().decode(this.#bytes(at, length)));
  }

  #isFolder(path) {
    return path === "" || [...this.#files.keys()].some((name) => name.startsWith(`${path}/`));
  }

  #stat(at, kind, size) {
    this.#bytes(at, 64).fill(0);
    this.#view.setUint8(at + 16, kind);
    this.#view.setBigUint64(at + 24, 1n, true);
    this.#view.setBigUint64(at + 32, BigInt(size), true);
    return ERRNO.success;
  }

  /** Give `each` the pieces of memory a read or write names. */
  #pieces(vectors, count, each) {
    let total = 0;
    for (let i = 0; i < count; i++) {
      const view = this.#view;
      const done = each(this.#bytes(view.getUint32(vectors + 8 * i, true), view.getUint32(vectors + 8 * i + 4, true)));
      total += done;
    }
    return total;
  }

  #say(bytes) {
    this.#line += new TextDecoder().decode(bytes);
    const lines = this.#line.split("\n");
    this.#line = lines.pop();
    lines.forEach((line) => this.#said(line));
  }

  #list(items, pointers, at) {
    for (const item of items) {
      const bytes = new TextEncoder().encode(item);
      this.#view.setUint32(pointers, at, true);
      this.#bytes(at, bytes.length).set(bytes);
      pointers += 4;
      at += bytes.length;
    }
    return ERRNO.success;
  }

  #wasi() {
    return {
      environ_sizes_get(count, size) {
        this.#view.setUint32(count, this.#environment.length, true);
        this.#view.setUint32(size, new TextEncoder().encode(this.#environment.join("")).length, true);
        return ERRNO.success;
      },
      environ_get(pointers, at) {
        return this.#list(this.#environment, pointers, at);
      },
      clock_time_get(clock, _precision, out) {
        const ms = clock === 0 ? Date.now() : performance.now();
        this.#view.setBigUint64(out, BigInt(Math.round(ms * 1e6)), true);
        return ERRNO.success;
      },
      random_get(at, length) {
        crypto.getRandomValues(this.#bytes(at, length));
        return ERRNO.success;
      },
      /** A sleep, the only thing waited for: over at once. */
      poll_oneoff(subscriptions, events, _count, done) {
        const view = this.#view;
        this.#bytes(events, 32).fill(0);
        view.setBigUint64(events, view.getBigUint64(subscriptions, true), true);
        view.setUint32(done, 1, true);
        return ERRNO.success;
      },
      sched_yield() {
        return ERRNO.success;
      },
      proc_exit(code) {
        throw new Error(`The emulator ended (${code})`);
      },
      fd_prestat_get(fd, out) {
        if (fd !== ROOT) return ERRNO.badf;
        this.#view.setUint32(out, 0, true);
        this.#view.setUint32(out + 4, 1, true);
        return ERRNO.success;
      },
      fd_prestat_dir_name(fd, at, length) {
        if (fd !== ROOT || length < 1) return ERRNO.badf;
        this.#bytes(at, 1)[0] = "/".charCodeAt(0);
        return ERRNO.success;
      },
      path_open(_folder, _follow, at, length, how, _rights, _inherited, flags, out) {
        const path = this.#path(at, length);
        const [create, folder, exclusive, truncate] = [1, 2, 4, 8].map((bit) => (how & bit) !== 0);
        let file = this.#files.get(path);
        if (!file && this.#isFolder(path)) {
          file = null;
        } else if (!file) {
          if (!create || folder) return ERRNO.noent;
          file = new File(new Uint8Array());
          this.#files.set(path, file);
        } else if (create && exclusive) {
          return ERRNO.exist;
        } else if (truncate) {
          file.resize(0);
        }
        const fd = this.#next++;
        this.#open.set(fd, { path, file, at: 0, append: (flags & 1) !== 0, changed: create });
        this.#view.setUint32(out, fd, true);
        return ERRNO.success;
      },
      path_filestat_get(_folder, _follow, at, length, out) {
        const path = this.#path(at, length);
        const file = this.#files.get(path);
        if (file) return this.#stat(out, REGULAR, file.size);
        return this.#isFolder(path) ? this.#stat(out, DIRECTORY, 0) : ERRNO.noent;
      },
      path_unlink_file(_folder, at, length) {
        return this.#files.delete(this.#path(at, length)) ? ERRNO.success : ERRNO.noent;
      },
      path_create_directory() {
        return ERRNO.success;
      },
      fd_close(fd) {
        const open = this.#open.get(fd);
        if (!open) return ERRNO.badf;
        this.#open.delete(fd);
        if (open.changed && open.file) this.#written(open.path);
        return ERRNO.success;
      },
      fd_fdstat_get(fd, out) {
        const open = this.#open.get(fd);
        if (!open && fd > ROOT) return ERRNO.badf;
        this.#bytes(out, 24).fill(0);
        const terminal = 2;
        this.#view.setUint8(out, fd < ROOT ? terminal : open?.file ? REGULAR : DIRECTORY);
        this.#view.setBigUint64(out + 8, RIGHTS, true);
        this.#view.setBigUint64(out + 16, RIGHTS, true);
        return ERRNO.success;
      },
      fd_filestat_get(fd, out) {
        const open = this.#open.get(fd);
        if (!open) return fd === ROOT ? this.#stat(out, DIRECTORY, 0) : ERRNO.badf;
        return open.file ? this.#stat(out, REGULAR, open.file.size) : this.#stat(out, DIRECTORY, 0);
      },
      fd_filestat_set_size(fd, size) {
        const file = this.#open.get(fd)?.file;
        if (!file) return ERRNO.badf;
        file.resize(Number(size));
        return ERRNO.success;
      },
      fd_filestat_set_times() {
        return ERRNO.success;
      },
      fd_sync() {
        return ERRNO.success;
      },
      /** Folders list nothing. */
      fd_readdir(_fd, _at, _length, _from, used) {
        this.#view.setUint32(used, 0, true);
        return ERRNO.success;
      },
      fd_seek(fd, offset, whence, out) {
        const open = this.#open.get(fd);
        if (!open?.file) return ERRNO.badf;
        const at = [0, open.at, open.file.size][whence] + Number(offset);
        if (!(at >= 0)) return ERRNO.inval;
        open.at = at;
        this.#view.setBigUint64(out, BigInt(at), true);
        return ERRNO.success;
      },
      fd_read(fd, vectors, count, out) {
        const open = this.#open.get(fd);
        if (!open) return ERRNO.badf;
        if (!open.file) return ERRNO.isdir;
        const read = this.#pieces(vectors, count, (into) => {
          const from = open.file.bytes.subarray(open.at, open.at + into.length);
          into.set(from);
          open.at += from.length;
          return from.length;
        });
        this.#view.setUint32(out, read, true);
        return ERRNO.success;
      },
      fd_write(fd, vectors, count, out) {
        const open = this.#open.get(fd);
        if (fd >= ROOT && !open?.file) return ERRNO.badf;
        if (open?.append) open.at = open.file.size;
        const wrote = this.#pieces(vectors, count, (from) => {
          if (open) {
            open.file.write(open.at, from);
            open.at += from.length;
          } else {
            this.#say(from);
          }
          return from.length;
        });
        this.#view.setUint32(out, wrote, true);
        return ERRNO.success;
      },
    };
  }
}
