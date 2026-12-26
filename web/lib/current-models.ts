import { getEnv, readBoundedKvJson } from "./kv";
import { DIRECTORY_BYTES, DIRECTORY_KEY, readDirectory } from "./model-directory";
import { REFRESH_EVERY_MS } from "./model-list-rules.mjs";

export async function currentModels() {
  const env = await getEnv();
  const directory = readDirectory(await readBoundedKvJson(env.CURATED_KV, DIRECTORY_KEY, DIRECTORY_BYTES));
  if (!directory) return null;
  const age = Date.now() - Date.parse(directory.updated);
  return { directory, delayed: age > REFRESH_EVERY_MS + 60 * 60 * 1000 };
}
