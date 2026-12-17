import { replaceExactlyOnce } from './redact-mcp-oauth-logs.mjs'

export function disableZodJit(bundle) {
  const output = replaceExactlyOnce(
    bundle,
    /var allowsEval = \/\* @__PURE__ \*\/ cached\(\(\) => \{\n  if \(globalConfig\.jitless\) \{\n[\s\S]*?\n\}\);\n/g,
    'var allowsEval = /* @__PURE__ */ cached(() => false);\n',
    'zod eval probe',
  )
  return replaceExactlyOnce(
    output,
    /  compile\(\) \{\n    const F = Function;\n[\s\S]*?\n    return factory\(\.\.\.Object\.values\(this\.closed\)\);\n  \}\n/g,
    '  compile() {\n    throw new Error("zod code generation is disabled in this bundle");\n  }\n',
    'zod parser code generator',
  )
}
