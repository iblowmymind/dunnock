// The files of a machine: its configuration and what that names, from a
// machine's folder on a web server or the same folder in a ZIP file.

/** Where the machine's folder is in the emulator's files. */
export const FOLDER = "/machine/";

const ZIP = [0x50, 0x4b];

/** The path of `name`, a file of the machine's folder. */
export function inFolder(name) {
  return FOLDER + name;
}

/**
 * Download `url`. `progress` is told of each piece: its bytes, and the
 * file's length with the first one, where the server gives it.
 */
export async function download(url, progress = () => {}) {
  let response;
  try {
    response = await fetch(url);
  } catch (error) {
    throw new Error(`${url} could not be downloaded: ${error.message}`);
  }
  if (!response.ok) throw new Error(`${url} could not be downloaded: ${response.status} ${response.statusText}`);
  // The length of a compressed answer is not the file's.
  const length = response.headers.has("content-encoding") ? 0 : Number(response.headers.get("content-length"));
  progress(0, length);
  const pieces = [];
  let size = 0;
  for (let reader = response.body.getReader(); ; ) {
    const { done, value } = await reader.read();
    if (done) break;
    pieces.push(value);
    size += value.length;
    progress(value.length, 0);
  }
  const bytes = new Uint8Array(size);
  let at = 0;
  for (const piece of pieces) {
    bytes.set(piece, at);
    at += piece.length;
  }
  return bytes;
}

async function inflate(bytes) {
  const inflated = new Blob([bytes]).stream().pipeThrough(new DecompressionStream("deflate-raw"));
  return new Uint8Array(await new Response(inflated).arrayBuffer());
}

/** The files in a ZIP file: pairs of name and contents. */
export async function unzip(zip) {
  const view = new DataView(zip.buffer, zip.byteOffset, zip.byteLength);
  const bad = () => new Error("The ZIP file is damaged or of a kind that can't be read");
  // The directory's end record is last, before a comment of up to 64 KB.
  let end = zip.length - 22;
  while (end >= 0 && view.getUint32(end, true) !== 0x06054b50) end--;
  if (end < 0) throw bad();
  const count = view.getUint16(end + 10, true);
  let at = view.getUint32(end + 16, true);
  const files = [];
  try {
    for (let i = 0; i < count; i++) {
      if (view.getUint32(at, true) !== 0x02014b50) throw bad();
      const method = view.getUint16(at + 10, true);
      const packed = view.getUint32(at + 20, true);
      const size = view.getUint32(at + 24, true);
      const [nameLength, extra, comment] = [28, 30, 32].map((field) => view.getUint16(at + field, true));
      const local = view.getUint32(at + 42, true);
      const name = new TextDecoder().decode(zip.subarray(at + 46, at + 46 + nameLength)).replaceAll("\\", "/");
      at += 46 + nameLength + extra + comment;
      // What macOS adds to a folder is not the machine's.
      if (name.endsWith("/") || name.startsWith("__MACOSX/")) continue;
      const from = local + 30 + view.getUint16(local + 26, true) + view.getUint16(local + 28, true);
      const data = zip.subarray(from, from + packed);
      if (method !== 0 && method !== 8) throw bad();
      const contents = method === 0 ? data.slice() : await inflate(data);
      if (contents.length !== size) throw bad();
      files.push([name, contents]);
    }
  } catch {
    throw bad();
  }
  return files;
}

/** The one configuration file nearest the top of a ZIP file. */
function configuration(names, url) {
  const depth = (name) => name.split("/").length;
  const configs = names.filter((name) => name.toLowerCase().endsWith(".cfg")).sort((a, b) => depth(a) - depth(b));
  if (configs.length === 0) throw new Error(`${url} has no configuration file (.cfg) in it`);
  if (configs.length > 1 && depth(configs[0]) === depth(configs[1])) throw new Error(`${url} has more than one configuration file: ${configs.join(", ")}`);
  return configs[0];
}

/**
 * Get the machine at `url` into `files`: a configuration file, whose disks
 * are beside it, or a ZIP file of the machine's folder. The files the page
 * has `given` stand in for those of the same name. Returns the path of the
 * configuration. `emulator` says what a configuration needs.
 */
export async function load(url, given, files, emulator, progress) {
  const first = await download(url, progress);
  const zipped = ZIP.every((byte, i) => first[i] === byte);
  let config;
  if (zipped) {
    const unzipped = await unzip(first);
    config = configuration(unzipped.map(([name]) => name), url);
    unzipped.forEach(([name, bytes]) => files.put(inFolder(name), bytes));
  } else {
    config = decodeURIComponent(new URL(url).pathname.split("/").pop());
    files.put(inFolder(config), first);
  }
  const folder = config.slice(0, config.lastIndexOf("/") + 1);
  given.forEach(([name, bytes]) => files.put(inFolder(folder + name), bytes));
  const needed = (await emulator).files(inFolder(config));
  await Promise.all(
    needed
      .filter((path) => !files.has(path))
      .map(async (path) => {
        const top = inFolder(folder);
        if (!path.startsWith(top)) throw new Error(`${path} is not in the machine's folder: a web page can't reach it`);
        const name = path.slice(top.length);
        if (zipped) throw new Error(`${name}, which the configuration names, is not in ${url}`);
        const at = new URL(name.split("/").map(encodeURIComponent).join("/"), url);
        files.put(path, await download(at.href, progress));
      }),
  );
  return { config: inFolder(config), folder: inFolder(folder) };
}
