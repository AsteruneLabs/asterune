export async function unpacked(url) {
  const answer = await fetch(url);
  if (!answer.ok) throw new Error(`Failed to download ${url} (HTTP ${answer.status})`);
  const blob = await answer.blob();
  const [one, two] = new Uint8Array(await blob.slice(0, 2).arrayBuffer());
  if (one !== 0x1f || two !== 0x8b) return blob.arrayBuffer();
  const stream = blob.stream().pipeThrough(new DecompressionStream("gzip"));
  return new Response(stream).arrayBuffer();
}

export async function unpackedFolder(folder) {
  const answer = await fetch(`${folder}files.json`);
  if (!answer.ok) throw new Error(`Failed to download ${folder}files.json (HTTP ${answer.status})`);
  const names = await answer.json();
  return Promise.all(
    names.map(async (name) => [name.replace(/\.gz$/, ""), await unpacked(folder + name)]),
  );
}
