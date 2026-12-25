// Run with --target android. A view moved among its siblings stays in the window: a page in it is not hidden and
// shown again (a blank frame), and the press that moved it still presses.
import { open, test } from "nsh/test";

test("a view that restacks keeps its page shown and its press", async () => {
  const app = await open("./Restack.tsx");
  await app.waitFor("text:page: loaded", { timeout: 20_000 });
  await app.press("id:plain");
  await app.waitFor("top=plain web=0 plain=1");
  for (let i = 1; i <= 4; i++) {
    await app.press("text:web");
    await app.waitFor(`top=web web=${i} plain=${i}`);
    await app.press("id:plain");
    await app.waitFor(`top=plain web=${i} plain=${i + 1}`);
  }
  await app.wait(300);
  await app.waitFor("text:page: loaded", { timeout: 500 });
});
