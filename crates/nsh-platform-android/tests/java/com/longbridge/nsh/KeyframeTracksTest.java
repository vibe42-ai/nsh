package com.longbridge.nsh;

import java.nio.ByteBuffer;

/**
 * Coverage for {@link KeyframeTracks}, what an app's own keyframes show at each point of an iteration. Plain JDK:
 *
 * <pre>
 * javac -d target/java-tests crates/nsh-platform-android/java/com/longbridge/nsh/KeyframeTracks.java \
 *   crates/nsh-platform-android/tests/java/com/longbridge/nsh/KeyframeTracksTest.java
 * java -cp target/java-tests com.longbridge.nsh.KeyframeTracksTest
 * </pre>
 */
public final class KeyframeTracksTest {
    private static final float[] LINEAR = {0, 0, 1, 1}, EASE_IN_OUT = {0.42f, 0, 0.58f, 1};

    public static void main(String[] args) {
        // Opacity 1 to 0.2, eased, and no transform.
        float[][] fade = {frame(0, EASE_IN_OUT, 1), frame(1, EASE_IN_OUT, 0.2f)};
        KeyframeTracks breathe = tracks(2, fade);
        check("it goes back the way it came", breathe.alternates());
        shows("the start", breathe, 0, 1, 0, 0, 0, 0, 0, 1, 1);
        shows("the middle", breathe, 0.5f, 0.6f, 0, 0, 0, 0, 0, 1, 1);
        shows("the end", breathe, 1, 0.2f, 0, 0, 0, 0, 0, 1, 1);
        // CSS's ease-in-out a quarter of the way: 0.1292.
        shows("eased", breathe, 0.25f, 1 - 0.8f * 0.12916f, 0, 0, 0, 0, 0, 1, 1);

        // Three frames of a transform, the opacity left alone; the middle one's curve stays put until its end.
        float[][] move = {
            frame(0, LINEAR, 0, 0, 0, 0, 0, 1, 1), frame(0.5f, new float[] {1, 0, 1, 0}, 10, -4, 0.5f, -1, 90, 2, 3),
            frame(1, LINEAR, 0, 0, 0, 0, 0, 1, 1),
        };
        KeyframeTracks turn = tracks(0, new float[0][], move);
        check("it only plays forwards", !turn.alternates());
        shows("between the first two", turn, 0.25f, 1, 5, -2, 0.25f, -0.5f, 45, 1.5f, 2);
        shows("at a frame", turn, 0.5f, 1, 10, -4, 0.5f, -1, 90, 2, 3);
        shows("late along the last curve", turn, 0.6f, 1, 9.9963f, -3.9985f, 0.4998f, -0.9996f, 89.967f, 2, 3);
        shows("backwards", tracks(1, new float[0][], move), 0.75f, 1, 5, -2, 0.25f, -0.5f, 45, 1.5f, 2);

        check("equal frames are the same animation", breathe.same(tracks(2, fade)));
        check("another direction is not", !breathe.same(tracks(0, fade)));
        check("other frames are not", !breathe.same(turn) && !breathe.same(null));
        System.out.println("ok");
    }

    private static float[] frame(float offset, float[] curve, float... values) {
        float[] frame = new float[values.length + 5];
        frame[0] = offset;
        System.arraycopy(values, 0, frame, 1, values.length);
        System.arraycopy(curve, 0, frame, 1 + values.length, 4);
        return frame;
    }

    private static KeyframeTracks tracks(int direction, float[][]... tracks) {
        ByteBuffer b = ByteBuffer.allocate(1024);
        b.putInt(direction);
        for (int i = 0; i < 2; i++) {
            float[][] track = i < tracks.length ? tracks[i] : new float[0][];
            b.putInt(track.length);
            for (float[] frame : track) for (float v : frame) b.putFloat(v);
        }
        b.flip();
        return new KeyframeTracks(b);
    }

    private static void shows(String what, KeyframeTracks tracks, float progress, float... expected) {
        float[] shown = new float[KeyframeTracks.VALUES];
        tracks.at(progress, shown);
        for (int i = 0; i < expected.length; i++) {
            check(what + ": " + java.util.Arrays.toString(shown), Math.abs(shown[i] - expected[i]) < 2e-3f);
        }
    }

    private static void check(String what, boolean ok) {
        if (!ok) throw new AssertionError(what);
    }
}
