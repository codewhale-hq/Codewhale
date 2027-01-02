import { readFileSync } from 'node:fs'
import { dirname, join } from 'node:path'
import { replaceExactlyOnce } from './redact-mcp-oauth-logs.mjs'

const OWN_MANIFEST = /createRequire\(import\.meta\.url\)\((["'])(\.\.\/package\.json)\1\)/g
const OTHER_FILE = /createRequire\(import\.meta\.url\)\((["'])\.{1,2}\/[^"']*\1\)/

export function inlineOwnManifest(source, path) {
  const inlined = source.replace(OWN_MANIFEST, (_call, _quote, specifier) => {
    const { name, version } = JSON.parse(readFileSync(join(dirname(path), specifier), 'utf8'))
    return `(${JSON.stringify({ name, version })})`
  })
  if (OTHER_FILE.test(inlined)) throw new Error(`${path} requires a file that the bundle does not carry`)
  return inlined
}

const ZOD_NAMESPACE = /^import \{ z(?: as ([\w$]+))? \} from (["'])zod\2;?$/gm
const RRULE_MEMBERS = /^const \{ Weekday, rrulestr \} = rrulePackage;$/gm

/** esbuild drops unused members of a namespace import, and none of a named import of one. */
export function shakeable(source) {
  return source
    .replace(ZOD_NAMESPACE, (_import, name = 'z') => `import * as ${name} from 'zod';`)
    .replace(RRULE_MEMBERS, ['Weekday', 'rrulestr'].map((name) => `const ${name} = /* @__PURE__ */ (() => rrulePackage.${name})();`).join('\n'))
}

/**
 * esbuild options for the upstream DSH libraries. The bundle is one file with
 * nothing beside it, so a library's read of its own manifest becomes its value.
 * zod keeps the one locale it uses and generates no parser code, and rrule is
 * left out while no library in the bundle reaches the functions that use it.
 */
export function dshLibraries(alias) {
  const source = (build, filter, change) => build.onLoad({ filter }, ({ path }) => ({
    contents: change(readFileSync(path, 'utf8'), path),
    loader: 'js',
    resolveDir: dirname(path),
  }))
  return {
    alias,
    plugins: [{
      name: 'dsh-libraries',
      setup(build) {
        source(build, /[\\/]node_modules[\\/]@deepseek-ai[\\/].*\.m?js$/, (text, path) => shakeable(inlineOwnManifest(text, path)))
        build.onResolve({ filter: /^rrule$/ }, async ({ path, pluginData, ...from }) => pluginData === 'resolved' ? undefined
          : { ...await build.resolve(path, { importer: from.importer, kind: from.kind, resolveDir: from.resolveDir, pluginData: 'resolved' }), sideEffects: false })
        source(build, /[\\/]node_modules[\\/]zod[\\/]v4[\\/]locales[\\/]index\.js$/, () => "export { default as en } from './en.js'\n")
        source(build, /[\\/]node_modules[\\/]zod[\\/]v4[\\/]core[\\/](?:util|doc|compile)\.js$/, (text, path) => replaceExactlyOnce(
          text,
          /const F = Function;/g,
          "const F = function () { throw new Error('zod code generation is disabled in this bundle'); };",
          `zod code generator in ${path}`,
        ))
      },
    }],
  }
}
