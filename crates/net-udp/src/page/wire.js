const HEAD_START = 1000;

const ignore = () => {};

function overSocket(address, on) {
  const socket = new WebSocket(address);
  socket.binaryType = "arraybuffer";
  const way = {
    quick: false,
    send: (bytes) => socket.send(bytes),
    unsent: () => socket.bufferedAmount,
    close: () => socket.close(),
  };
  socket.onopen = () => on.opened(way);
  socket.onmessage = ({ data }) => on.heard(way, new Uint8Array(data));
  socket.onclose = () => on.closed(way);
  return way;
}

async function each(stream, take) {
  const reader = stream.getReader();
  for (;;) {
    const { value, done } = await reader.read();
    if (done) return;
    take(value);
  }
}

function overTransport(address, on) {
  const transport = new WebTransport(address, { congestionControl: "low-latency" });
  const { datagrams } = transport;
  const writer = (datagrams.createWritable?.() ?? datagrams.writable).getWriter();
  const inStream = async (bytes) => {
    const stream = (await transport.createUnidirectionalStream()).getWriter();
    await stream.write(bytes);
    await stream.close();
  };
  let unsent = 0;
  const way = {
    quick: true,
    send(bytes) {
      const kept = bytes.slice();
      const fits = kept.length <= datagrams.maxDatagramSize;
      unsent += kept.length;
      (fits ? writer.write(kept) : inStream(kept)).catch(ignore).then(() => {
        unsent -= kept.length;
      });
    },
    unsent: () => unsent,
    close: () => transport.close(),
  };
  transport.ready.then(() => {
    on.opened(way);
    each(datagrams.readable, (bytes) => on.heard(way, bytes)).catch(ignore);
    each(transport.incomingUnidirectionalStreams, (stream) =>
      new Response(stream)
        .arrayBuffer()
        .then((bytes) => on.heard(way, new Uint8Array(bytes)), ignore),
    ).catch(ignore);
  }, ignore);
  const closed = () => on.closed(way);
  transport.closed.then(closed, closed);
  return way;
}

export class Wire {
  #way;
  #tried = new Set();
  #over = false;
  #later;

  constructor(socket, transport, opened, heard, closed) {
    const on = {
      opened: (way) => {
        if (this.#way || this.#over) return way.close();
        this.#way = way;
        this.#forgetOthers();
        opened();
      },
      heard: (way, bytes) => {
        if (!this.#over && way === this.#way) heard(bytes);
      },
      closed: (way) => {
        this.#tried.delete(way);
        if (this.#over || (this.#way && way !== this.#way)) return;
        if (!this.#way && this.#later) return bySocket();
        if (!this.#way && this.#tried.size > 0) return;
        this.#over = true;
        closed();
      },
    };
    const bySocket = () => {
      clearTimeout(this.#later);
      this.#later = undefined;
      try {
        this.#tried.add(overSocket(socket, on));
      } catch (error) {
        console.warn(error);
        on.closed();
      }
    };
    if (transport && globalThis.WebTransport) {
      try {
        this.#tried.add(overTransport(transport, on));
        this.#later = setTimeout(bySocket, HEAD_START);
        return;
      } catch (error) {
        console.warn(error);
      }
    }
    this.#tried.add(overSocket(socket, on));
  }

  #forgetOthers() {
    clearTimeout(this.#later);
    this.#later = undefined;
    for (const way of this.#tried) if (way !== this.#way) way.close();
  }

  open() {
    return !this.#over && this.#way !== undefined;
  }

  quick() {
    return this.#way?.quick ?? false;
  }

  unsent() {
    return this.#way?.unsent() ?? 0;
  }

  send(bytes) {
    if (this.open()) this.#way.send(bytes);
  }

  close() {
    this.#over = true;
    this.#forgetOthers();
    this.#way?.close();
  }
}
