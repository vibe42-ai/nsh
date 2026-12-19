// A case of the API's test suite (docs/dev/compatibility.md): `BackHandler`
// in a window of the app's own. The desktops' back keys in a window (Escape,
// Alt+Left, Command+[ on macOS, the mouse's back button) go to the listeners
// added in it, as Android's back button goes to the app's; a dialog open in
// the window takes them first, and the listeners do not hear that press.
import { Text, View, signal } from "nsh";
import { Button, Dialog } from "nsh/base";
import { BackHandler } from "nsh/mobile";

export default function WindowBack() {
  const presses = signal(0);
  const open = signal(false);
  const stop = BackHandler.on("press", () => {
    presses.set(presses() + 1);
    return true;
  });
  return (
    <View style={{ flex: 1, paddingTop: 20 }}>
      <Text>{`Back presses: ${presses()}, listening ${typeof stop === "function"}`}</Text>
      <Button onPress={() => open.set(true)}>
        <Text>Open dialog</Text>
      </Button>
      <Dialog open={open()} onOpenChange={(e) => open.set(e.open)}>
        <Text>Window dialog</Text>
      </Dialog>
    </View>
  );
}
