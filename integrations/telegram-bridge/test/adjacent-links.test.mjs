import assert from "node:assert/strict";
import test from "node:test";
import { telegramMessageBody } from "../src/lib.mjs";

test("Telegram preserves adjacent links and balanced parentheses in URLs", () => {
  const first = "https://example.invalid/one";
  const second = "https://example.invalid/two(a(b))";
  assert.deepEqual(telegramMessageBody(`[First](${first})[Second](${second}).`), {
    text: `[First](${first})[Second](https://example.invalid/two(a(b\\)\\))\\.`,
    parse_mode: "MarkdownV2",
  });
  assert.deepEqual(
    telegramMessageBody(`[First](${first}/my_path)[Second](${second}).`, { markdown: false }),
    {
      text: `First (${first}/my_path)Second (${second}).`,
    },
  );
  assert.deepEqual(
    telegramMessageBody(`[\`foo_bar\`](${first}/a_b) and [**bold** \`baz_qux\`](${second}).`, { markdown: false }),
    {
      text: `foo_bar (${first}/a_b) and bold baz_qux (${second}).`,
    },
  );
});
