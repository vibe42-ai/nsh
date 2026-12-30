import { mount, signal, Text, View } from "nsh";
import { Window } from "nsh/desktop";
import { Input } from "nsh/base";

// A pane that takes dropped text and, inside it, a box that takes files
// only, a field and a disabled pane: the text let go on each goes to the
// nearest view that takes it, except on the field, which keeps it.
function App() {
  const heard = signal("nothing");
  const box = { width: 100, height: 40 };
  return (
    <View
      testID="pane"
      style={{ width: 300, height: 300 }}
      onTextDrop={(e) => heard.set(`pane ${e.text}|${e.html}|${e.pagePosition.x},${e.pagePosition.y}`)}
    >
      <View testID="files" style={box} onFileDrop={() => heard.set("files")} />
      <Input testID="field" style={box} />
      <View testID="inner" style={box} onTextDrop={(e) => heard.set(`inner ${e.text}|${e.html}`)} />
      <View testID="disabled" style={box} disabled onTextDrop={() => heard.set("disabled")} />
      <Text>{`Heard: ${heard()}`}</Text>
    </View>
  );
}

mount(() => <Window id="main">{App}</Window>);
