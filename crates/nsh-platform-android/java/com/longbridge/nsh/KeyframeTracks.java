package com.longbridge.nsh;

import java.nio.ByteBuffer;
import java.util.Arrays;

/**
 * An app's own keyframes (`animationName` with frames; `encode.rs` `keyframe_tracks`): what each point of an
 * iteration shows of the view's opacity and adds to its transform. Plain JDK ({@code KeyframeTracksTest}).
 */
final class KeyframeTracks {
    /** What {@link #at} writes: opacity, x and y in dp, x and y in fractions of the size, degrees, x and y scale. */
    static final int VALUES = 8;
    private static final int TRANSFORM_VALUES = VALUES - 1;

    /** 0 normal, 1 reverse, 2 alternate, 3 alternate-reverse. */
    private final int direction;
    private final Track opacity, transform;

    KeyframeTracks(ByteBuffer b) {
        direction = b.getInt();
        opacity = new Track(b, 1);
        transform = new Track(b, TRANSFORM_VALUES);
    }

    /** Whether every other iteration plays backwards. */
    boolean alternates() {
        return direction == 2 || direction == 3;
    }

    /**
     * What shows {@code progress} (0 to 1) of the way through an iteration, in {@code out}. The odd iterations of
     * ones that {@link #alternates} count down from 1.
     */
    void at(float progress, float[] out) {
        if (direction == 1 || direction == 3) progress = 1 - progress;
        Arrays.fill(out, 0);
        out[0] = out[VALUES - 2] = out[VALUES - 1] = 1;
        opacity.at(progress, out, 0);
        transform.at(progress, out, 1);
    }

    boolean same(KeyframeTracks o) {
        return o != null && direction == o.direction && Arrays.equals(opacity.frames, o.opacity.frames)
                && Arrays.equals(transform.frames, o.transform.frames);
    }

    /** The frames of one channel, the first at 0 and the last at 1; none: it is left alone. */
    private static final class Track {
        final int width;
        /** Per frame: its place, its `width` values, then the control points of the curve to the next. */
        final float[] frames;

        Track(ByteBuffer b, int width) {
            this.width = width;
            frames = new float[b.getInt() * (width + 5)];
            for (int i = 0; i < frames.length; i++) frames[i] = b.getFloat();
        }

        void at(float progress, float[] out, int start) {
            int stride = width + 5, last = frames.length - stride;
            if (last < 0) return;
            int from = 0;
            while (from < last && frames[from + stride] <= progress) from += stride;
            int to = Math.min(from + stride, last);
            float length = frames[to] - frames[from];
            float t = length > 0 ? bezier(frames, from + 1 + width, (progress - frames[from]) / length) : 0;
            for (int i = 1; i <= width; i++) {
                float a = frames[from + i];
                out[start + i - 1] = a + (frames[to + i] - a) * t;
            }
        }
    }

    /** CSS's {@code cubic-bezier()} of the control points at {@code c[i..]}, as the core's (`transition.rs`). */
    private static float bezier(float[] c, int i, float x) {
        if (x <= 0) return 0;
        if (x >= 1) return 1;
        float cx = 3 * c[i], bx = 3 * (c[i + 2] - c[i]) - cx, ax = 1 - cx - bx;
        float cy = 3 * c[i + 1], by = 3 * (c[i + 3] - c[i + 1]) - cy, ay = 1 - cy - by;
        // x only grows along the curve.
        float low = 0, high = 1, t = x;
        for (int step = 0; step < 24; step++) {
            float error = ((ax * t + bx) * t + cx) * t - x;
            if (Math.abs(error) < 1e-6f) break;
            if (error < 0) low = t;
            else high = t;
            float slope = (3 * ax * t + 2 * bx) * t + cx;
            float next = t - error / slope;
            // Newton's step, or half of what is left where the curve is flat.
            t = next > low && next < high ? next : (low + high) / 2;
        }
        return ((ay * t + by) * t + cy) * t;
    }
}
