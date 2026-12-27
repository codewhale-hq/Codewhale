#!/usr/bin/env node
import { readFileSync, writeFileSync } from "node:fs";
import { dirname, relative, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { REPO_ROOT } from "./facts-lib.mjs";
import { DOCS_INDEX_PATH, renderDocsIndex } from "./docs-sources-lib.mjs";

const webDir = resolve(dirname(fileURLToPath(import.meta.url)), "..");
const path = resolve(REPO_ROOT, DOCS_INDEX_PATH);
const expected = renderDocsIndex(webDir, REPO_ROOT);
if (process.argv.includes("--check")) {
  if (readFileSync(path, "utf8") !== expected) {
    console.error(`${relative(process.cwd(), path)} is stale; run: node web/scripts/derive-docs-index.mjs`);
    process.exit(1);
  }
} else {
  writeFileSync(path, expected);
}
