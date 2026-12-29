// A key a view binds in its own event handler (`keymap.bind` in `onFocus`) is
// its window's: another window's fields keep theirs, though the first window
// keeps its focus while the other one has the keyboard. Only a real desktop
// (`nsh test --target linux`, `macos`, `windows`) tells: headless has one
// focus for every window.
import { open, test } from "nsh/test";

test("a key bound in a field's onFocus stays in the field's window", async () => {
  const app = await open("./fixtures/keymap-windows.tsx", { platform: "macos", width: 600, height: 400 });
  await app.press("open");
  await app.waitFor("id:other");
  await app.type("id:bar", "a");
  await app.keyboard.press("enter");
  await app.waitFor("text:Bar 1 Other 0");
  await app.type("id:other", "b");
  await app.keyboard.press("enter");
  await app.waitFor("text:Bar 1 Other 1");
  await app.type("id:bar", "c");
  await app.keyboard.press("enter");
  await app.waitFor("text:Bar 2 Other 1");
});
