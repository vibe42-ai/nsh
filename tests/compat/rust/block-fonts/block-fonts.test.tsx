import { expect, open, test } from "nsh/test";

test("a UI set chooses the fonts of text blocks, not their height", async () => {
  const app = await open("./App.tsx");
  await app.press("id:show");
  await app.waitFor("text:Asked: en hangul, en ideographs, ja ideographs");
  for (const id of ["latin", "chinese", "japanese", "korean", "system"]) {
    expect((await app.layout(`id:${id}`)).height).toBe(20);
  }
});
