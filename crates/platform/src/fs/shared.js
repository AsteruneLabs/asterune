export function offer(look, read, list, write, remove) {
  globalThis.asteruneFiles = { look, read, list, write, remove };
}

let files;

export function borrow() {
  files = parent === globalThis ? undefined : parent.asteruneFiles;
  return files !== undefined;
}

export const look = (path) => files?.look(path);
export const read = (path) => files?.read(path);
export const list = (path) => files?.list(path);
export const write = (path, bytes) => files?.write(path, bytes);
export const remove = (path) => files?.remove(path);
