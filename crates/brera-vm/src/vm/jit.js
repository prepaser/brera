export function compile(bytes, memory) {
  const module = new WebAssembly.Module(bytes);
  return new WebAssembly.Instance(module, { jit: { memory } }).exports.run;
}

export function invoke(run, ptr) {
  run(ptr);
}
