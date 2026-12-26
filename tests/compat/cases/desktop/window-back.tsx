// A case of the API's test suite (docs/dev/compatibility.md): `BackHandler`
// in a window of the app's own. The desktops' back keys in a window (Escape,
// Alt+Left, Command+[ on macOS, the mouse's back button) go to the listeners
// added in it before its stacks, as Android's back button goes to the app's;
// a dialog open in the window takes them first, and the listeners do not
// hear that press.
import { Text, View, signal } from "nsh";
import { Button, createNavStack, Dialog, NavPage, NavStack } from "nsh/base";
import { BackHandler } from "nsh/mobile";

export default function WindowBack() {
  const presses = signal(0);
  const open = signal(false);
  const nav = createNavStack<string>(["first", "second"]);
  BackHandler.on("press", () => {
    presses.set(presses() + 1);
    return true;
  });
  return (
    <View style={{ flex: 1, paddingTop: 20 }}>
      <Text>{`Back presses: ${presses()}`}</Text>
      <Button onPress={() => open.set(true)}>
        <Text>Open dialog</Text>
      </Button>
      <NavStack state={nav} style={{ flex: 1 }}>
        {(route) => (
          <NavPage title={route}>
            <Text>{`Page ${route}`}</Text>
          </NavPage>
        )}
      </NavStack>
      <Dialog open={open()} onOpenChange={(e) => open.set(e.open)}>
        <Text>Window dialog</Text>
      </Dialog>
    </View>
  );
}
