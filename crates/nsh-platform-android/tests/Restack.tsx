// Two boxes, one with a web view, that lift themselves over the other as a press goes down on them. The page tells
// when it stops or starts being shown, as it does when its view leaves the window and comes back.
import { mount, signal, Text, View, WebView } from "nsh";

const page = `<!doctype html><html><head><meta name="viewport" content="width=device-width,initial-scale=1"></head>
<body style="margin:0;background:#cde"><script>
addEventListener("visibilitychange", () => window.nsh.postMessage(document.visibilityState));
addEventListener("load", () => window.nsh.postMessage("loaded"));</script></body></html>`;

function App() {
  const top = signal<"web" | "plain">("plain");
  const presses = signal({ web: 0, plain: 0 });
  const page_ = signal<string[]>([]);
  const Lifts = (props: { id: "web" | "plain"; children?: unknown }) => (
    <View
      testID={props.id}
      onPressDown={() => top.set(props.id)}
      onPress={() => presses.set({ ...presses(), [props.id]: presses()[props.id] + 1 })}
      style={{ height: 160, padding: 12, backgroundColor: "#ddd", zIndex: top() === props.id ? 2 : 1 }}
    >
      <Text>{props.id}</Text>
      {props.children}
    </View>
  );
  return (
    <View style={{ flex: 1, paddingTop: 60, gap: 8 }}>
      <Text>{`top=${top()} web=${presses().web} plain=${presses().plain}`}</Text>
      <Text>{`page: ${page_().join(" ")}`}</Text>
      <Lifts id="web">
        <WebView html={page} onMessage={({ data }) => page_.set([...page_(), String(data)])} style={{ height: 80 }} />
      </Lifts>
      <Lifts id="plain" />
    </View>
  );
}

mount(() => <App />);
