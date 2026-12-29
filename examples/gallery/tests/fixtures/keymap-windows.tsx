import { keymap, mount, signal, Text, View } from "nsh";
import { Input } from "nsh/base";
import { Window } from "nsh/desktop";

// A field in each of two windows. The main window's binds Return in its
// `onFocus` and lets go of it in its `onBlur`, as a view does for its own
// keys; a window keeps its focus while another one has the keyboard, so the
// binding stays while the second window is typed in.
const bar = signal(0);
const other = signal(0);

function Other() {
  return (
    <View style={{ flex: 1, padding: 12 }}>
      <Input testID="other" onSubmit={() => other.set(other() + 1)} style={{ height: 32 }} />
    </View>
  );
}

function App() {
  let unbind: (() => void) | undefined;
  return (
    <View class="flex-1 bg-background" style={{ padding: 12, gap: 8 }}>
      <Text class="text-foreground">{() => `Bar ${bar()} Other ${other()}`}</Text>
      <View testID="open" onPress={() => Window.open(Other, { id: "other", defaultSize: { width: 300, height: 200 } })} style={{ width: 24, height: 24 }} />
      <Input
        testID="bar"
        onFocus={() => (unbind = keymap.bind("enter", () => bar.set(bar() + 1), { when: "always", overFocused: true }))}
        onBlur={() => unbind?.()}
        style={{ height: 32 }}
      />
    </View>
  );
}

mount(() => <Window id="main">{App}</Window>);
