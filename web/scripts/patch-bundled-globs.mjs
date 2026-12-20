import { createHash } from 'node:crypto';
import { readFileSync, writeFileSync } from 'node:fs';
import { dirname, join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

const digest = value => createHash('sha256').update(value).digest('hex');
const upstreamFixes = [
  'https://github.com/isaacs/minimatch/commit/77a0f5c4b80bdc641c3c930a1d9edf5ad2db57f8',
  'https://github.com/isaacs/node-glob/commit/4682e8c9babee1b385202ede36389634e12076d7'
];
const reviewed = [
  {
    "package": "next",
    "version": "16.4.6",
    "file": "dist/compiled/@vercel/nft/index.js",
    "original": "e436d398b2263fb87a2d8ee3d9dab8db2544c684ba9bc1c0d4ab4e67acbab207",
    "patched": "3acafac86a359647efceec23f1a838103911dadd5ab63ee3a5b8afa661d20a37",
    "edits": [
      {
        "before": "firstPhasePreProcess(e){let t=false;",
        "after": "firstPhasePreProcess(e){const{braceExpandMax=100_000}=this.options;let t=false;",
        "count": 1
      },
      {
        "before": "if(!c||c===\".\"||c===\"..\"||!u||u===\".\"||u===\"..\"){continue}",
        "after": "if(!c||c===\".\"||c===\"..\"||!u||u===\".\"||u===\"..\"||e.length>=braceExpandMax){continue}",
        "count": 1
      },
      {
        "before": "secondPhasePreProcess(e){for(let t=0;",
        "after": "secondPhasePreProcess(e){if(e.length>1000)return e;for(let t=0;",
        "count": 1
      },
      {
        "before": "walkCB(e,t,s){if(this.signal?.aborted)s();",
        "after": "walkCB(e,t,s){if(this.signal?.aborted)return s();",
        "count": 1
      },
      {
        "before": "walkCB2(e,t,s,r){if(this.#p(e))return r();if(this.signal?.aborted)r();",
        "after": "walkCB2(e,t,s,r){if(this.#p(e))return r();if(this.signal?.aborted)return r();",
        "count": 1
      },
      {
        "before": "walkCBSync(e,t,s){if(this.signal?.aborted)s();",
        "after": "walkCBSync(e,t,s){if(this.signal?.aborted)return s();",
        "count": 1
      },
      {
        "before": "walkCB2Sync(e,t,s,r){if(this.#p(e))return r();if(this.signal?.aborted)r();",
        "after": "walkCB2Sync(e,t,s,r){if(this.#p(e))return r();if(this.signal?.aborted)return r();",
        "count": 1
      },
      {
        "before": "onResume(e){if(this.signal?.aborted)return;if(!this.paused)",
        "after": "onResume(e){if(!this.paused)",
        "count": 1
      }
    ]
  },
  {
    "package": "cf",
    "version": "1.2.0",
    "file": "dist/wrangler-migration-5c948e92.mjs",
    "original": "c6125d8fede6aded777a233dfb6377a5e55bd34d80473cefcb65544a117b743e",
    "patched": "6624bb4aeea4667301c8a29f627773be75fa12d0410846496318a47490f0b9a3",
    "edits": [
      {
        "before": "firstPhasePreProcess(e){let t=!1;",
        "after": "firstPhasePreProcess(e){const{braceExpandMax=100_000}=this.options;let t=!1;",
        "count": 1
      },
      {
        "before": "if(a!==`..`||!o||o===`.`||o===`..`||!s||s===`.`||s===`..`)continue;",
        "after": "if(a!==`..`||!o||o===`.`||o===`..`||!s||s===`.`||s===`..`||e.length>=braceExpandMax)continue;",
        "count": 1
      },
      {
        "before": "secondPhasePreProcess(e){for(let t=0;t<e.length-1;t++)",
        "after": "secondPhasePreProcess(e){if(e.length>1000)return e;for(let t=0;t<e.length-1;t++)",
        "count": 1
      }
    ]
  },
  {
    "package": "cf",
    "version": "1.2.0",
    "file": "dist/d1-036ee590.mjs",
    "original": "38741b77850ae4f0c7c45959c1fd4aa8146e4a4252876e8179e2c37b30396b4a",
    "patched": "38741b77850ae4f0c7c45959c1fd4aa8146e4a4252876e8179e2c37b30396b4a",
    "edits": []
  },
  {
    "package": "wrangler",
    "version": "4.169.0",
    "file": "wrangler-dist/cli.js",
    "original": "c695f459d5b998cf44f28874a4fe7878cee4d7263970ed90141ca0f2ce6d6ac3",
    "patched": "3b21a8a73d0f4fc73cd0277fd90c889d6b2e9cfd1470732e9d09aba0e45974e7",
    "edits": [
      {
        "before": "firstPhasePreProcess(globParts) {\n\t\t\tlet didSomething = false;",
        "after": "firstPhasePreProcess(globParts) {\n\t\t\tconst { braceExpandMax = 100_000 } = this.options;\n\t\t\tlet didSomething = false;",
        "count": 1
      },
      {
        "before": "if (!p || p === \".\" || p === \"..\" || !p2 || p2 === \".\" || p2 === \"..\") continue;",
        "after": "if (!p || p === \".\" || p === \"..\" || !p2 || p2 === \".\" || p2 === \"..\" || globParts.length >= braceExpandMax) continue;",
        "count": 1
      },
      {
        "before": "secondPhasePreProcess(globParts) {\n\t\t\tfor (let i = 0; i < globParts.length - 1; i++)",
        "after": "secondPhasePreProcess(globParts) {\n\t\t\tif (globParts.length > 1000) return globParts;\n\t\t\tfor (let i = 0; i < globParts.length - 1; i++)",
        "count": 1
      }
    ]
  }
];

export function patchBundledGlobs({ root = resolve(dirname(fileURLToPath(import.meta.url)), '..'), checkOnly = false } = {}) {
  const lock = JSON.parse(readFileSync(join(root, 'package-lock.json'), 'utf8'));
  const pending = [];
  const copies = reviewed.map(entry => {
    const path = 'node_modules/' + entry.package;
    const pkg = JSON.parse(readFileSync(join(root, path, 'package.json'), 'utf8'));
    if (pkg.name !== entry.package || pkg.version !== entry.version || lock.packages?.[path]?.version !== pkg.version) throw new Error('Unreviewed bundled glob version or lock mismatch: ' + path);
    const target = join(root, path, entry.file);
    const source = readFileSync(target, 'utf8');
    const hash = digest(source);
    if (hash !== entry.patched) {
      if (checkOnly || hash !== entry.original) throw new Error('Unreviewed or unpatched glob bundle: ' + target);
      let patched = source;
      for (const edit of entry.edits) {
        if (patched.split(edit.before).length - 1 !== edit.count) throw new Error('Bundled glob patch anchor changed: ' + target);
        patched = patched.split(edit.before).join(edit.after);
      }
      if (digest(patched) !== entry.patched) throw new Error('Bundled glob patch digest mismatch: ' + target);
      pending.push({ path: target, source: patched });
    }
    return { package: entry.package, version: pkg.version, file: path + '/' + entry.file, sha256: entry.patched };
  });
  if (!checkOnly) for (const file of pending) writeFileSync(file.path, file.source);
  return { upstreamFixes, copies };
}
if (process.argv[1] && resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  console.log(JSON.stringify({ mitigation: 'bounded bundled preprocessing and cancelled traversal', ...patchBundledGlobs() }));
}
