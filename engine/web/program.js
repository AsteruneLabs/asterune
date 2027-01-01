export async function program(url, heard) {
  const answer = await fetch(url);
  if (!answer.ok) throw new Error(`The program could not be downloaded (${answer.status}).`);
  const total = Number(answer.headers.get("content-length")) || undefined;
  let loaded = 0;
  const counted = answer.body.pipeThrough(
    new TransformStream({
      transform(bytes, on) {
        loaded += bytes.length;
        heard(loaded, total);
        on.enqueue(bytes);
      },
    }),
  );
  const [look, all] = counted.tee();
  const reader = look.getReader();
  const { value: first } = await reader.read();
  reader.cancel();
  const packed = first?.[0] === 0x1f && first?.[1] === 0x8b;
  const wasm = packed ? all.pipeThrough(new DecompressionStream("gzip")) : all;
  return new Response(wasm, { headers: { "content-type": "application/wasm" } });
}
