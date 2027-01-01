const LIMIT = 512 * 2 ** 20;

const answer = (request) =>
  new Promise((resolve, reject) => {
    request.onsuccess = () => resolve(request.result);
    request.onerror = () => reject(request.error);
  });

let opening;
let used;

function open() {
  opening ??= (async () => {
    const request = indexedDB.open("asterune.received", 1);
    request.onupgradeneeded = () => {
      request.result.createObjectStore("files");
      request.result.createObjectStore("used");
    };
    const database = await answer(request);
    const store = database.transaction("used").objectStore("used");
    const [names, facts] = await Promise.all([
      answer(store.getAllKeys()),
      answer(store.getAll()),
    ]);
    used = new Map(names.map((name, at) => [name, facts[at]]));
    return database;
  })();
  return opening;
}

export async function find(name) {
  try {
    const database = await open();
    if (!used.has(name)) return undefined;
    const change = database.transaction(["files", "used"], "readwrite");
    const found = await answer(change.objectStore("files").get(name));
    const fact = { size: found.length, at: Date.now() };
    used.set(name, fact);
    change.objectStore("used").put(fact, name);
    return found;
  } catch {
    return undefined;
  }
}

export async function keep(name, bytes) {
  const kept = bytes.slice();
  try {
    const database = await open();
    if (used.has(name) || kept.length > LIMIT) return;
    const change = database.transaction(["files", "used"], "readwrite");
    const [files, facts] = ["files", "used"].map((store) => change.objectStore(store));
    let total = kept.length;
    for (const { size } of used.values()) total += size;
    const oldest = [...used].sort(([, one], [, other]) => one.at - other.at);
    for (const [old, { size }] of oldest) {
      if (total <= LIMIT) break;
      total -= size;
      used.delete(old);
      files.delete(old);
      facts.delete(old);
    }
    const fact = { size: kept.length, at: Date.now() };
    used.set(name, fact);
    files.put(kept, name);
    facts.put(fact, name);
    change.onabort = () => used.delete(name);
  } catch {
  }
}
