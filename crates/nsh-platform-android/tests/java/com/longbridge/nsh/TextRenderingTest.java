package com.longbridge.nsh;

import android.graphics.Bitmap;
import android.graphics.Canvas;
import android.text.Layout;

/**
 * How text is drawn, whatever its font: sizes and advances in fractions of a pixel, a stroke as thick in white as in
 * black, a glyph raise that moves the glyphs alone, and a shader all threads can share.
 *
 * <p>An instrumentation on a device or emulator, built and run as {@link SelectionGeometryTest} (package
 * {@code com.longbridge.nsh.renderingtest}, run with {@code am instrument --no-hidden-api-checks}). It prints
 * {@code PASS} or {@code FAIL} per check and {@code ok} when all pass.
 */
public final class TextRenderingTest extends android.app.Instrumentation {
    /** The scale of a 420 dpi phone: most sizes in points are fractions of a pixel. */
    private static final float DENSITY = 2.625f;
    private static final String TEXT = "Team AVATAR To We, 11 Type";

    private final StringBuilder report = new StringBuilder();

    @Override
    public void onCreate(android.os.Bundle arguments) {
        super.onCreate(arguments);
        start();
    }

    @Override
    public void onStart() {
        super.onStart();
        report.append("API ").append(android.os.Build.VERSION.SDK_INT).append('\n');
        int failed = 0;
        failed += run("a text's width is its size times the font's advances", TextRenderingTest::advances);
        failed += run("a raise moves the glyphs and not the line", TextRenderingTest::raise);
        failed += run("glyphs cover as much in every color", TextRenderingTest::coverage);
        failed += run("the shader all paints share keeps its native object", TextRenderingTest::shared);
        report.append(failed == 0 ? "ok" : failed + " failed").append('\n');
        android.os.Bundle result = new android.os.Bundle();
        result.putString(android.app.Instrumentation.REPORT_KEY_STREAMRESULT, report.toString());
        finish(failed == 0 ? android.app.Activity.RESULT_OK : android.app.Activity.RESULT_CANCELED, result);
    }

    private interface Check {
        String run() throws Exception;
    }

    private int run(String what, Check check) {
        String problem;
        try {
            problem = check.run();
        } catch (Throwable t) {
            problem = t.toString();
        }
        report.append(problem == null ? "PASS " : "FAIL ").append(what).append(problem == null ? "" : ": " + problem).append('\n');
        return problem == null ? 0 : 1;
    }

    /** {@link #TEXT} on one line, in points. */
    private static Layout layout(float size, float lineHeight, float raise, int color) {
        int[] ints = {0, TEXT.length(), 400, 0, color, 0, -1, -1, 0, 0, 0, -1};
        float[] floats = new float[TextLayouts.SPAN_FLOATS];
        floats[0] = size;
        floats[1] = lineHeight;
        floats[9] = raise;
        TextLayouts.Prepared p = (TextLayouts.Prepared) TextLayouts.prepare(TEXT, ints, floats, new String[0],
                TextLayouts.ALIGN_LEFT, 0, 0, DENSITY, 0, 0, 0, 0, 0, new float[0], null, 400, false, size, lineHeight,
                "en");
        return p.layout(p.desired());
    }

    private static String advances() {
        // Large enough for a rounded advance not to show.
        float em = layout(400, 0, 0, 0xff000000).getLineWidth(0) / (400 * DENSITY);
        for (float size : new float[] {10.5f, 11, 12, 13, 14, 15, 17, 20}) {
            float width = layout(size, 0, 0, 0xff000000).getLineWidth(0) / (size * DENSITY);
            if (Math.abs(width - em) > 0.002f * TEXT.length()) return width + " em wide at " + size + ", not " + em;
        }
        return null;
    }

    /** The first and last rows {@code l} draws on in black, and all it covers. */
    private static float[] ink(Layout l, int paper) {
        int width = l.getWidth(), height = l.getHeight() + 80;
        Bitmap bitmap = Bitmap.createBitmap(width, height, Bitmap.Config.ARGB_8888);
        bitmap.eraseColor(paper);
        Canvas canvas = new Canvas(bitmap);
        canvas.translate(0, 40);
        l.draw(canvas);
        int[] row = new int[width];
        int first = -1, last = -1, away = 0;
        for (int y = 0; y < height; y++) {
            bitmap.getPixels(row, 0, width, 0, y, width, 1);
            int before = away;
            for (int pixel : row) away += Math.abs((pixel & 255) - (paper & 255));
            if (away == before) continue;
            if (first < 0) first = y;
            last = y;
        }
        return new float[] {first, last, away / 255f};
    }

    private static String raise() {
        Layout plain = layout(14, 21, 0, 0xff000000);
        float[] at = ink(plain, 0xffffffff);
        for (float points : new float[] {3, 0.5f, -2}) {
            Layout raised = layout(14, 21, points, 0xff000000);
            if (raised.getHeight() != plain.getHeight() || raised.getLineBaseline(0) != plain.getLineBaseline(0)) {
                return "the line moved with a raise of " + points;
            }
            float[] moved = ink(raised, 0xffffffff);
            int pixels = Math.round(points * DENSITY);
            if (moved[0] != at[0] - pixels || moved[1] != at[1] - pixels) {
                return "raised by " + points + ", the glyphs moved from " + at[0] + " to " + moved[0];
            }
        }
        return null;
    }

    private static String coverage() {
        // Before Android 9 the renderer weighs the glyphs by their color.
        if (android.os.Build.VERSION.SDK_INT < 28) return null;
        float black = ink(layout(14, 21, 0, 0xff000000), 0xffffffff)[2];
        float white = ink(layout(14, 21, 0, 0xffffffff), 0xff000000)[2];
        return Math.abs(white / black - 1) < 0.01f ? null : "white covers " + white + " px, black " + black;
    }

    /** Made anew while another thread is about to draw with it, it would end the process there. */
    private static String shared() throws ReflectiveOperationException {
        android.graphics.Shader shader = TextLayouts.textPaint(new android.graphics.Paint()).getShader();
        if (shader == null) return null;
        java.lang.reflect.Field object = android.graphics.Shader.class.getDeclaredField("mNativeInstance");
        object.setAccessible(true);
        Canvas canvas = new Canvas(Bitmap.createBitmap(40, 40, Bitmap.Config.ARGB_8888));
        long before = object.getLong(shader);
        for (int i = 0; i < 10; i++) {
            canvas.drawText("a", 10, 30, TextLayouts.textPaint(new android.graphics.Paint()));
            if (object.getLong(shader) != before) return "another after " + (i + 1) + " draws";
        }
        return null;
    }
}
