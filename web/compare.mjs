// Each input is a JSON string. Let serde_json parse database counters once.
export async function comparePlans(wasm, request) {
  const raw = new TextEncoder().encode(JSON.stringify(request));
  const { instance } = await WebAssembly.instantiate(wasm);
  const api = instance.exports;
  const start = api.prepare(raw.length);
  if (!start) throw Error('Comparison exceeds the 8 MiB encoded request limit.');
  new Uint8Array(api.memory.buffer, start, raw.length).set(raw);
  const address = api.analyze();
  const bytes = new Uint8Array(api.memory.buffer, address, api.result_size());
  const data = JSON.parse(new TextDecoder().decode(bytes));
  if (data.error) throw Error(data.error);
  return data;
}
