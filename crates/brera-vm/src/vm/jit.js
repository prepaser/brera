let scratch;

export function compile(bytes) {
  const module = new WebAssembly.Module(bytes);
  scratch ??= new WebAssembly.Memory({ initial: 1, maximum: 1 });
  return new WebAssembly.Instance(module, { jit: { scratch } }).exports.run;
}

export function invoke(run, values) {
  const words = new BigInt64Array(scratch.buffer, 0, values.length);
  words.set(values);
  run();
  values.set(words);
}

export function iterate(run, limit, values) {
  const result = run(limit, ...values);
  values.set(result.slice(1));
  return limit - result[0];
}
