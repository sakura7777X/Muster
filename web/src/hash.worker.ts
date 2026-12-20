import { sha256 } from "@noble/hashes/sha2.js";
import { bytesToHex } from "@noble/hashes/utils.js";

self.onmessage = async ({ data: file }: { data: File }) => {
  try {
    const hash = sha256.create();
    const step = 4 * 1024 * 1024;
    let last = 0;
    for (let i = 0; i < file.size; i += step) {
      hash.update(new Uint8Array(await file.slice(i, i + step).arrayBuffer()));
      if (performance.now() - last > 150) {
        self.postMessage({
          percent: Math.floor(
            (100 * Math.min(i + step, file.size)) / file.size,
          ),
        });
        last = performance.now();
      }
    }
    self.postMessage({ sha: bytesToHex(hash.digest()) });
  } catch {
    self.postMessage({ error: true });
  }
};
