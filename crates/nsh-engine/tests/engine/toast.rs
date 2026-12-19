//! `nsh/base`'s `Toast` with an `accessibilityLabel` mounts from TSX without
//! writing a signal in a component body or an effect: debug builds warn of
//! each such write.

use nsh_core::platform::Os;
use nsh_engine::Environment;

use crate::{
    components::{shows, start_with, until},
    logs,
};

const APP: &str = r#"import { mount, Text } from "nsh";
import { Toast, ToastStack } from "nsh/base";
import { Window } from "nsh/desktop";
console.log("toast app starts");
mount(() => (
  <Window id="main">
    <ToastStack placement="bottomCenter" class="w-80">
      <Toast accessibilityLabel="Saved">
        <Text>Saved</Text>
      </Toast>
      <Toast accessibilityLabel="Copied">
        <Text>Copied</Text>
      </Toast>
    </ToastStack>
    <Text>Toasts mounted</Text>
  </Window>
));
"#;

#[test]
fn toasts_with_a_label_mount_without_signal_write_warnings() {
    logs::capture();
    let (_engine, rx) = start_with(
        APP,
        Environment {
            os: Os::MacOs,
            ..Environment::default()
        },
        None,
        None,
    );
    let batches = until(&rx, |b| shows(b, "Toasts mounted"));
    assert!(
        batches.iter().any(|b| shows(b, "Toasts mounted")),
        "the app mounted"
    );
    // Only this engine's lines: the capture is shared by the whole binary.
    let warned = logs::lines_containing_on_thread_of("toast app starts", "a signal was written in");
    assert!(warned.is_empty(), "{warned:?}");
}
