import { mount, signal, Text, View } from "nsh";
import { Asked } from "app/native";

const runs = signal("");

mount(() => (
  <View class="flex-1 items-start gap-2 p-4" style={{ lineHeight: 20 }}>
    <Text testID="latin">Native</Text>
    <Text testID="chinese">Native 永</Text>
    <Text testID="japanese">Native 永あ</Text>
    <Text testID="korean">Native 한글</Text>
    <Text testID="system" style={{ fontFamily: "ui-cjk, sans-serif" }}>
      永
    </Text>
    <View testID="show" onPress={() => runs.set(Asked.runs().join(", "))}>
      <Text>Asked: {runs()}</Text>
    </View>
  </View>
));
