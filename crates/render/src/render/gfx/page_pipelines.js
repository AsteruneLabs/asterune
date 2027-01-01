class Later {
  constructor(make) {
    this.make = make;
    this.pipeline = undefined;
  }
  get now() {
    return (this.pipeline ??= this.make());
  }
  getBindGroupLayout(index) {
    return this.now.getBindGroupLayout(index);
  }
}

let asked = 0;
const compiling = new Set();

export function compilePipelinesAside() {
  if (!globalThis.GPUDevice) return;
  for (const kind of ["Render", "Compute"]) {
    const device = GPUDevice.prototype;
    const make = device[`create${kind}Pipeline`];
    const begin = device[`create${kind}PipelineAsync`];
    device[`create${kind}Pipeline`] = function (descriptor) {
      if (descriptor.layout === "auto") return make.call(this, descriptor);
      const later = new Later(() => make.call(this, descriptor));
      const ticket = asked++;
      compiling.add(ticket);
      begin
        .call(this, descriptor)
        .then((pipeline) => (later.pipeline ??= pipeline), () => later.now)
        .finally(() => compiling.delete(ticket));
      return later;
    };
  }
  for (const pass of [GPURenderPassEncoder, GPURenderBundleEncoder, GPUComputePassEncoder]) {
    const set = pass.prototype.setPipeline;
    pass.prototype.setPipeline = function (pipeline) {
      set.call(this, pipeline instanceof Later ? pipeline.now : pipeline);
    };
  }
}

export const pipelinesAsked = () => asked;

export const pipelinesCompiled = () => asked - compiling.size;

export function pipelinesReady(count) {
  for (const ticket of compiling) if (ticket < count) return false;
  return true;
}
