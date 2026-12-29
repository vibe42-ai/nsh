package com.longbridge.nsh;

import android.os.Build;
import android.os.LocaleList;
import java.io.File;
import java.nio.file.Files;
import java.util.Locale;

/**
 * Which font each character is drawn in ({@link TextFaces}), and that text in the app's own fonts falls back to the
 * one the system's text does. Devices have fonts of their own, so it compares what they answer and knows no font by
 * name; a check a device has no fonts for is skipped.
 *
 * <p>An instrumentation on a device or emulator, built and run as {@link SelectionGeometryTest} (package
 * {@code com.longbridge.nsh.facestest}).
 */
public final class TextFacesTest extends android.app.Instrumentation {
    private static final String[] LANGUAGES = {"zh-Hans", "zh-Hant", "zh-HK", "ja", "ko"};
    private static final int[] WEIGHTS = {400, 500, 600, 700};
    /** The Latin font of the system, registered as an app's own. */
    private static final String OWN = "'Faces Test'";

    private final StringBuilder report = new StringBuilder();

    @Override
    public void onCreate(android.os.Bundle arguments) {
        super.onCreate(arguments);
        start();
    }

    @Override
    public void onStart() {
        super.onStart();
        report.append("API ").append(Build.VERSION.SDK_INT).append('\n');
        TextLayouts.cacheDir = getContext().getCacheDir();
        int failed = 0;
        if (Build.VERSION.SDK_INT < 31) {
            failed += run("Android does not say, and nothing is made up", TextFacesTest::unknown);
        } else {
            failed += run("the language and the weight pick the font", TextFacesTest::languageAndWeight);
            failed += run("ui-cjk is the font the system falls back to", () -> likeTheSystem("ui-cjk, sans-serif"));
            failed += run("an app's font falls back to it too", TextFacesTest::own);
            failed += run("the user's languages decide where the text's does not", TextFacesTest::userLanguages);
            failed += run("punctuation takes the font ui-cjk is", TextFacesTest::punctuation);
            failed += run("characters another font has are apart", TextFacesTest::apart);
        }
        failed += run("a picture has 96 pixels to an em", TextFacesTest::picture);
        report.append(failed == 0 ? "ok" : failed + " failed").append('\n');
        android.os.Bundle result = new android.os.Bundle();
        result.putString(android.app.Instrumentation.REPORT_KEY_STREAMRESULT, report.toString());
        finish(failed == 0 ? android.app.Activity.RESULT_OK : android.app.Activity.RESULT_CANCELED, result);
    }

    private interface Check {
        String run() throws Exception;
    }

    private static final class Skipped extends Exception {
        Skipped(String why) {
            super(why);
        }
    }

    private int run(String what, Check check) {
        String problem;
        try {
            problem = check.run();
        } catch (Skipped s) {
            report.append("SKIP ").append(what).append(": ").append(s.getMessage()).append('\n');
            return 0;
        } catch (Throwable t) {
            problem = t.toString();
        }
        report.append(problem == null ? "PASS " : "FAIL ").append(what).append(problem == null ? "" : ": " + problem).append('\n');
        return problem == null ? 0 : 1;
    }

    private static Object prepared(String text, String family, int weight, String language, float size) {
        int[] ints = {0, text.length(), weight, 0, 0xff000000, 0, family == null ? -1 : 0, -1, 0, 0, 0, -1};
        float[] floats = new float[TextLayouts.SPAN_FLOATS];
        floats[0] = size;
        return TextLayouts.prepare(text, ints, floats, family == null ? new String[0] : new String[] {family},
                TextLayouts.ALIGN_LEFT, 0, 0, 2.625f, 0, 0, 0, 0, 0, new float[0], family, weight, false, size, 0,
                language);
    }

    /** The font of each UTF-16 unit of {@code text}; null where no font is told. */
    private static String[] faces(String text, String family, int weight, String language) {
        Object[] found = TextLayouts.faces(prepared(text, family, weight, language, 14));
        int[] runs = (int[]) found[0];
        String[] names = (String[]) found[1], faces = new String[text.length()];
        int end = 0;
        for (int i = 0; i < runs.length; i += 3) {
            if (runs[i] < end || runs[i + 1] <= runs[i]) throw new IllegalStateException("runs out of order");
            end = runs[i + 1];
            for (int at = runs[i]; at < end; at++) faces[at] = names[runs[i + 2]];
        }
        return faces;
    }

    private static String face(String character, String family, int weight, String language) {
        return faces(character, family, weight, language)[0];
    }

    private static String sample(String language) {
        return language.equals("ja") ? "\u3042" : language.equals("ko") ? "\uD55C" : "\u6C38";
    }

    private static String unknown() {
        return TextLayouts.faces(prepared("\u6C38", null, 400, "ja", 14)) == null ? null : "it says something";
    }

    private static String languageAndWeight() throws Skipped {
        String chinese = face("\u6C38", null, 400, "zh-Hans"), japanese = face("\u6C38", null, 400, "ja");
        if (chinese == null || japanese == null) throw new Skipped("no font has the ideograph");
        if (!chinese.equals(face("\u6C38", null, 400, "zh-Hans"))) return "the same text is in another font";
        if (chinese.equals(face("\u6C38", null, 700, "zh-Hans"))) return "bold is regular: " + chinese;
        if (chinese.equals(japanese)) throw new Skipped("one font for Chinese and Japanese");
        return null;
    }

    /** {@code family} sets every language's characters at every weight in the font the system's text has them in. */
    private static String likeTheSystem(String family) throws Skipped {
        boolean any = false;
        for (String language : LANGUAGES) {
            for (int weight : WEIGHTS) {
                String text = sample(language) + "\u570B";
                String[] system = faces(text, null, weight, language), here = faces(text, family, weight, language);
                for (int i = 0; i < text.length(); i++) {
                    any |= system[i] != null;
                    if (!java.util.Objects.equals(system[i], here[i])) {
                        return language + " " + weight + ": " + here[i] + ", not " + system[i];
                    }
                }
                // As drawn, not only by name.
                float drawn = ink(text, family, weight, language, 14), wanted = ink(text, null, weight, language, 14);
                if (Math.abs(drawn / wanted - 1) > 0.002f) return language + " " + weight + ": " + drawn + " em² of ink, not " + wanted;
            }
        }
        if (!any) throw new Skipped("no font has the characters");
        return null;
    }

    private static String own() throws Exception {
        File file = null;
        for (android.graphics.fonts.Font font : android.graphics.fonts.SystemFonts.getAvailableFonts()) {
            if (font.getFile() == null || !face("a", null, 400, "en").contains(font.getFile().getPath())) continue;
            file = font.getFile();
        }
        if (file == null || !file.canRead()) throw new Skipped("the system's font is no file");
        String error = TextLayouts.registerFont("Faces Test", Files.readAllBytes(file.toPath()), 100, 900, false);
        if (error != null) return error;
        String own = face("a", OWN, 400, "en");
        if (own.equals(face("a", null, 400, "en"))) return "the registered font is not used";
        if (own.equals(face("\u6C38", OWN, 400, "zh-Hans"))) throw new Skipped("the system's font has the ideographs");
        String problem = likeTheSystem(OWN + ", sans-serif");
        return problem != null ? problem : likeTheSystem(OWN + ", ui-cjk, sans-serif");
    }

    /** English text for a reader of English and Japanese has its ideographs in the font Japanese text has. */
    private static String userLanguages() throws Skipped {
        String[] at = new String[3];
        LocaleList before = LocaleList.getDefault();
        try {
            int i = 0;
            for (String user : new String[] {"zh-Hans", "ja", "ko"}) {
                LocaleList.setDefault(new LocaleList(Locale.US, Locale.forLanguageTag(user)));
                String wanted = face("\u6C38", null, 400, user);
                for (String language : new String[] {"en", null}) {
                    for (String family : new String[] {null, "ui-cjk, sans-serif"}) {
                        String here = face("\u6C38", family, 400, language);
                        if (!java.util.Objects.equals(wanted, here)) {
                            return "in " + language + " for a reader of " + user + ": " + here + ", not " + wanted;
                        }
                    }
                }
                at[i++] = wanted;
            }
        } finally {
            LocaleList.setDefault(before);
        }
        if (java.util.Objects.equals(at[0], at[1])) throw new Skipped("one font for Chinese and Japanese");
        return null;
    }

    private static String punctuation() throws Skipped {
        String text = "\u201C\u6C38\u201D\u2026";
        for (String language : LANGUAGES) {
            String[] faces = faces(text, "ui-cjk, sans-serif", 400, language);
            if (faces[1] == null) throw new Skipped("no font has the ideograph");
            for (String face : faces) if (!faces[1].equals(face)) return language + ": " + face + " beside " + faces[1];
        }
        return null;
    }

    private static String apart() throws Skipped {
        // An emoji, a rare kana, a character of no font, then one after another with single characters between them.
        String text = "\u6C38\uD83D\uDE00\u6C38\uD82C\uDC02\u6C38\u6C38\uE000\u6C38a\u6C38";
        String[] faces = faces(text, null, 400, "zh-Hans");
        String han = faces[0];
        if (han == null) throw new Skipped("no font has the ideograph");
        for (int i : new int[] {3, 6, 7, 9, 11}) if (!han.equals(faces[i])) return "the ideograph at " + i + " is in " + faces[i];
        for (int i : new int[] {1, 4, 8, 10}) {
            String alone = face(text.substring(i, text.offsetByCodePoints(i, 1)), null, 400, "zh-Hans");
            if (!java.util.Objects.equals(alone, faces[i])) return "the character at " + i + " is in " + faces[i] + ", alone in " + alone;
        }
        if (han.equals(faces[1])) return "the emoji is in the ideographs' font";
        return null;
    }

    /** The pixels {@code text} covers in ems squared. */
    private static float ink(String text, String family, int weight, String language, float size) {
        float[] out = new float[4];
        byte[] alpha = TextLayouts.rasterize(prepared(text, family, weight, language, size), out);
        double covered = 0;
        for (byte a : alpha) covered += (a & 255) / 255.0;
        float em = out[3] * size;
        return (float) (covered / (em * em));
    }

    private static String picture() {
        for (float size : new float[] {10, 14, 36.5f, 60, 200}) {
            float[] out = new float[4];
            byte[] alpha = TextLayouts.rasterize(prepared("H\u6C38", null, 400, "zh-Hans", size), out);
            int width = (int) out[0], height = (int) out[1];
            if (alpha.length != width * height) return "not its own size at " + size;
            float em = out[3] * size;
            if (em < 95.99f) return em + " pixels to an em at " + size;
            // The feet of an H stand on the baseline, on a whole row.
            int baseline = Math.round(out[2]), left = 0;
            if (baseline != out[2]) return "the baseline is at " + out[2] + " at " + size;
            while (left < width && !covered(alpha, width, left, baseline - 1)) left++;
            if (left == width) return "nothing stands on the baseline at " + size;
            if (covered(alpha, width, left, baseline)) return "the H reaches under the baseline at " + size;
        }
        float small = ink("\u6C38\u570B", null, 400, "zh-Hans", 10), large = ink("\u6C38\u570B", null, 400, "zh-Hans", 60);
        return Math.abs(small / large - 1) < 0.01f ? null : small + " em² of ink at 10, " + large + " at 60";
    }

    private static boolean covered(byte[] alpha, int width, int x, int y) {
        return (alpha[y * width + x] & 255) > 127;
    }
}
