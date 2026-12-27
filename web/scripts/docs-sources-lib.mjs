import { readFileSync, writeFileSync, existsSync } from "node:fs";
import { resolve, sep } from "node:path";
import { createHash } from "node:crypto";

export function readDocTopics(webDir) {
  const path = resolve(webDir, "lib", "docs-map.ts");
  if (!existsSync(path)) throw new Error(`missing docs registry: ${path}`);
  const source = readFileSync(path, "utf8");
  const topics = [];
  const pattern = /\{\s*id:\s*"(\w[^"]*)",\s*slug:\s*"(\w[^"]*)",[\s\S]*?repoSource:\s*(\[[^\]]+\]|"[^"]+")/g;
  for (const match of source.matchAll(pattern)) {
    const paths = match[3].startsWith("[")
      ? match[3].match(/"([^"]+)"/g)?.map((value) => value.slice(1, -1)) ?? []
      : [match[3].slice(1, -1)];
    topics.push({ id: match[1], slug: match[2], repoSource: paths });
  }
  if (topics.length === 0) throw new Error("empty docs registry");
  return topics;
}

export function deriveAgentDocs(webDir, repoRoot) {
  return readDocTopics(webDir).map((topic) => ({
    id: topic.id, slug: topic.slug,
    sources: topic.repoSource.map((path) => {
      const absolute = resolve(repoRoot, path.split("#", 1)[0]);
      if (!absolute.startsWith(resolve(repoRoot) + sep)) throw new Error(`invalid doc source: ${path}`);
      const content = readFileSync(absolute, "utf8");
      return { path, sha256: createHash("sha256").update(content).digest("hex"), content };
    }),
  }));
}

export function writeAgentDocs(webDir, repoRoot) {
  writeFileSync(
    resolve(webDir, "data", "agent-docs.generated.json"),
    `${JSON.stringify(deriveAgentDocs(webDir, repoRoot), null, 2)}\n`,
  );
}

export const DOCS_INDEX_PATH = "crates/engine/src/install_info/docs_index.generated.json";

function readTopicCopy(webDir) {
  const source = readFileSync(resolve(webDir, "lib", "docs-map.ts"), "utf8");
  const registry = source.slice(source.indexOf("DOC_TOPICS: DocTopic[] = ["));
  const text = (value) => JSON.parse(`"${value}"`);
  const copy = new Map();
  for (const block of registry.split(/\n  \{\n(?=    id: ")/).slice(1)) {
    const slug = block.match(/^    slug: "([^"]+)"/m)?.[1];
    const title = block.match(/label: \{ en: "((?:[^"\\]|\\.)*)"/)?.[1];
    const description = block.match(/description: \{\s*en:\s*(?:[A-Za-z_]+\s*\?\s*)?"((?:[^"\\]|\\.)*)"/)?.[1];
    if (!slug || !title || !description) throw new Error(`unreadable docs topic: ${block.slice(0, 80)}`);
    copy.set(slug, {
      title: text(title),
      description: text(description),
      hasPage: /hasPage: true/.test(block),
      sitePath: block.match(/sitePath: "([^"]+)"/)?.[1],
    });
  }
  return copy;
}

export function renderDocsIndex(webDir, repoRoot) {
  const copy = readTopicCopy(webDir);
  const pages = readDocTopics(webDir).map((topic) => {
    const entry = copy.get(topic.slug);
    if (!entry) throw new Error(`docs topic has no copy: ${topic.slug}`);
    const sections = new Set();
    for (const path of topic.repoSource) {
      const body = readFileSync(resolve(repoRoot, path.split("#", 1)[0]), "utf8").replace(/^```[\s\S]*?^```/gm, "");
      for (const [, heading] of body.matchAll(/^## +(.+?)\s*$/gm)) {
        sections.add(heading.replace(/\[([^\]]+)\]\([^)]*\)/g, "$1").replaceAll("`", ""));
      }
    }
    const page = entry.sitePath ? `en/${entry.sitePath}` : `en/docs/${topic.slug}`;
    return {
      slug: topic.slug,
      title: entry.title,
      description: entry.description,
      url: `https://codewhale.net/${entry.hasPage ? page : `docs-markdown/${topic.slug}.md`}`,
      source: topic.repoSource[0],
      sections: [...sections],
    };
  });
  return `${JSON.stringify(pages, null, 1)}\n`;
}
