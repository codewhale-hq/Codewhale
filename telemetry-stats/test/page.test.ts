import { spawnSync } from "node:child_process";
import { fileURLToPath } from "node:url";
import { readdirSync, readFileSync } from "node:fs";
import { describe, expect, it } from "vitest";

const PUBLIC = new URL("../public/", import.meta.url);
const read = (name: string) => readFileSync(new URL(name, PUBLIC), "utf8");
const TEXT_FILES = readdirSync(PUBLIC).filter((name) => /\.(html|css|js|svg)$/.test(name));

describe("dashboard page", () => {
  it("parses every client script as JavaScript", () => {
    for (const name of TEXT_FILES.filter((file) => file.endsWith(".js"))) {
      const result = spawnSync(process.execPath, ["--check", fileURLToPath(new URL(name, PUBLIC))], { encoding: "utf8" });
      expect(result.status, result.stderr).toBe(0);
    }
  });

  it("ships every file it needs and names nothing on another host", () => {
    expect(TEXT_FILES.sort()).toEqual(["app.js", "charts.js", "format.js", "index.html", "mark.svg", "styles.css", "theme.js"]);
    expect(readdirSync(new URL("fonts/", PUBLIC)).sort()).toEqual(["Geist-Variable.woff2", "GeistMono-Variable.woff2", "OFL.txt"]);
    for (const name of TEXT_FILES) {
      const urls = read(name).match(/https?:\/\/[^\s"'`)]+/g) ?? [];
      expect(urls.filter((url) => !url.startsWith("http://www.w3.org/")), name).toEqual([]);
      expect(read(name), name).not.toMatch(/@import|\/\/fonts\.|cdn\./);
    }
  });

  it("works under the strict Content-Security-Policy: no inline script, style or handler", () => {
    const html = read("index.html");
    expect(html).not.toMatch(/<script(?![^>]*\bsrc=)[^>]*>/);
    expect(html).not.toMatch(/<style|\sstyle=|\son[a-z]+=/);
    expect(html.match(/<script[^>]*src="([^"]+)"/g)).toEqual(['<script src="/theme.js"', '<script type="module" src="/app.js"']);
    for (const name of ["app.js", "charts.js", "format.js", "theme.js"]) expect(read(name), name).not.toMatch(/\beval\(|new Function|innerHTML|insertAdjacentHTML|document\.write|setAttribute\("style"/);
  });

  it("is one labelled page with a section for each question and honest empty states", () => {
    const html = read("index.html");
    expect(html).toContain('<html lang="en">');
    expect(html.match(/<h1/g)).toHaveLength(1);
    for (const id of ["week", "usage", "retention", "activation", "surfaces", "features", "reliability", "models", "releases", "feedback", "trust"]) {
      expect(html, id).toContain(`<section id="${id}"`);
      expect(html, id).toContain(`aria-labelledby="${id}-h"`);
      expect(html, id).toContain(`href="#${id}"`);
    }
    expect(html).toContain('class="skip"');
    const app = read("app.js");
    expect(app).toContain("No schema 7 reports yet; these appear after the next client release.");
    expect(app).toContain("fewer than 20 reports");
    expect(app).toMatch(/with fewer than 20 \$\{unit\} \$\{hidden === 1 \? "is" : "are"\} not shown/);
    expect(app).not.toMatch(/models\.models\.map\(|versions\.rows\.map\(/);
    expect(app).not.toMatch(/\busers?\b/i);
    expect(read("styles.css")).toContain("prefers-reduced-motion: reduce");
    expect(read("styles.css")).toContain('[data-theme="light"]');
  });
});
