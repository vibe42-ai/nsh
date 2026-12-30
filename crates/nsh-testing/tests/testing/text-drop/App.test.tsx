import { expect, open, test } from "nsh/test";

test("dropped text goes to the nearest view that takes it", async () => {
  const app = await open("./App.tsx");
  await app.dropText("id:inner", "ls\n", "<b>ls</b>");
  await app.waitFor("Heard: inner ls\n|<b>ls</b>");
  await app.dropText("id:files", "ls");
  await app.waitFor("Heard: pane ls||50,20");
  await app.dropText("id:disabled", "pwd");
  await app.waitFor("Heard: pane pwd||50,140");
});

test("a field keeps the text dropped on it", async () => {
  const app = await open("./App.tsx");
  await expect(() => app.dropText("id:field", "ls")).rejects.toThrow("keeps the text");
  expect(app.texts()).toContain("Heard: nothing");
});
