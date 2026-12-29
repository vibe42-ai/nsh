package com.longbridge.nsh;

import android.annotation.TargetApi;
import android.graphics.Paint;
import android.graphics.Typeface;
import android.graphics.fonts.Font;
import android.graphics.fonts.FontFamily;
import android.graphics.fonts.FontStyle;
import android.graphics.fonts.FontVariationAxis;
import android.graphics.text.PositionedGlyphs;
import android.graphics.text.TextRunShaper;
import android.os.Build;
import android.os.LocaleList;
import android.text.TextPaint;
import android.text.TextShaper;
import java.io.File;
import java.io.IOException;
import java.util.ArrayList;
import java.util.Arrays;
import java.util.Map;
import java.util.TreeMap;

/**
 * The fonts Android draws characters in, after every fallback: read from shaped glyphs, which say so from Android 12
 * on. Before it nothing does, and nothing here is called.
 */
@TargetApi(31)
final class TextFaces implements TextShaper.GlyphsConsumer {
    private final String text;
    /** Start, end and index in {@link #names} of each stretch of characters in one font. */
    private int[] runs = new int[12];
    private int count;
    private final ArrayList<String> names = new ArrayList<>();

    private TextFaces(String text) {
        this.text = text;
    }

    /**
     * The fonts {@code p}, a line, is drawn in: an {@code int[]} of the start, the end and the font of each stretch of
     * characters, and the {@code String[]} of what the fonts are called. Characters no font has are in none.
     */
    static Object[] of(TextLayouts.Prepared p) {
        TextFaces faces = new TextFaces(p.text.toString());
        if (!faces.text.isEmpty()) {
            TextShaper.shapeText(p.text, 0, faces.text.length(), p.direction, p.paint, faces);
        }
        return new Object[] {Arrays.copyOf(faces.runs, faces.count * 3), faces.names.toArray(new String[0])};
    }

    /** The glyphs of a run of one style and direction, in {@code paint}. */
    @Override
    public void accept(int start, int length, PositionedGlyphs glyphs, TextPaint paint) {
        if (fontEnd(glyphs, 0) == glyphs.glyphCount()) {
            add(start, start + length, glyphs, 0, paint);
            return;
        }
        // Glyphs do not say which characters they are of, so more and more of the run's clusters are shaped until
        // another font comes in. Always from the run's start: a character may stay in the font of those before it, but
        // does not depend on the clusters after it, and Android 15, shaping from the middle of a word, finds no glyph
        // for some characters of two UTF-16 units. The direction, which is not known here, picks no font.
        int[] ends = new int[length];
        int clusters = 0;
        for (int at = start; at < start + length; ) {
            int next = paint.getTextRunCursor(text, start, start + length, false, at, Paint.CURSOR_AFTER);
            at = next > at ? next : start + length;
            ends[clusters++] = at;
        }
        // `glyph` is the first of the clusters from `first` on.
        for (int first = 0, glyph = 0; first < clusters; ) {
            // The clusters from `first` to `last` are in one font, those to `limit` are not.
            int last = first, limit = clusters, step = 1;
            PositionedGlyphs shaped = shape(start, ends[last], length, paint);
            while (last + 1 < limit) {
                int next = limit < clusters ? (last + limit) >>> 1 : Math.min(last + step, clusters - 1);
                PositionedGlyphs more = shape(start, ends[next], length, paint);
                if (fontEnd(more, glyph) == more.glyphCount()) {
                    last = next;
                    shaped = more;
                    step *= 2;
                } else {
                    limit = next;
                }
            }
            add(first == 0 ? start : ends[first - 1], ends[last], shaped, glyph, paint);
            first = last + 1;
            glyph = shaped.glyphCount();
        }
    }

    /** The characters {@code start} to {@code end} of the run {@code start} to {@code start + length}. */
    private PositionedGlyphs shape(int start, int end, int length, Paint paint) {
        return TextRunShaper.shapeTextRun(text, start, end - start, start, length, 0, 0, false, paint);
    }

    /** Adds the characters {@code start} to {@code end}, whose glyphs start at {@code glyph}. */
    private void add(int start, int end, PositionedGlyphs glyphs, int glyph, Paint paint) {
        if (glyph >= glyphs.glyphCount() || glyphs.getGlyphId(glyph) == 0) return;
        String name = name(glyphs, glyph, paint);
        int face = names.indexOf(name);
        if (face < 0) {
            face = names.size();
            names.add(name);
        }
        int last = count * 3 - 3;
        if (count > 0 && runs[last + 1] == start && runs[last + 2] == face) {
            runs[last + 1] = end;
            return;
        }
        if (count * 3 == runs.length) runs = Arrays.copyOf(runs, runs.length * 2);
        runs[count * 3] = start;
        runs[count * 3 + 1] = end;
        runs[count * 3 + 2] = face;
        count++;
    }

    /**
     * The first glyph after {@code first} that is not in the same font at the same setting, or how many glyphs there
     * are. Glyphs no font has are apart from those of the font that stands in for it.
     */
    private static int fontEnd(PositionedGlyphs glyphs, int first) {
        int i = first + 1;
        for (; i < glyphs.glyphCount(); i++) {
            if ((glyphs.getGlyphId(i) == 0) != (glyphs.getGlyphId(first) == 0)) break;
            if (!glyphs.getFont(i).equals(glyphs.getFont(first))) break;
            if (Build.VERSION.SDK_INT >= 35 && (glyphs.getWeightOverride(i) != glyphs.getWeightOverride(first)
                    || glyphs.getItalicOverride(i) != glyphs.getItalicOverride(first)
                    || glyphs.getFakeBold(i) != glyphs.getFakeBold(first)
                    || glyphs.getFakeItalic(i) != glyphs.getFakeItalic(first))) {
                break;
            }
        }
        return Math.min(i, glyphs.glyphCount());
    }

    /**
     * What tells the font of a glyph, shaped with {@code paint}, from every other: its file, its place in a collection,
     * its axes, and how Android changes its outlines.
     */
    private static String name(PositionedGlyphs glyphs, int glyph, Paint paint) {
        Typeface asked = paint.getTypeface();
        Font font = glyphs.getFont(glyph);
        File file = font.getFile();
        StringBuilder name = new StringBuilder();
        if (file != null) name.append(file.getPath());
        else name.append("source ").append(font.getSourceIdentifier());
        if (font.getTtcIndex() != 0) name.append('#').append(font.getTtcIndex());
        for (Map.Entry<String, Float> axis : axes(glyphs, glyph).entrySet()) {
            name.append(' ').append(axis.getKey()).append('=').append(axis.getValue());
        }
        // Axes the paint holds itself, which the font does not say (`TextLayouts.paintAxes`).
        String held = paint.getFontVariationSettings();
        if (held != null) name.append(' ').append(held);
        if (Build.VERSION.SDK_INT >= 35) {
            if (glyphs.getFakeBold(glyph)) name.append(" bold");
            if (glyphs.getFakeItalic(glyph)) name.append(" oblique");
        } else if (asked != null) {
            // Android 12 to 14 emboldens and slants without saying so, only ever for a style the font does not have:
            // that style stands for it. Weights it draws alike may then have two names, never two outlines one.
            if (asked.getWeight() > font.getStyle().getWeight()) name.append(" for ").append(asked.getWeight());
            if (asked.isItalic() && font.getStyle().getSlant() == FontStyle.FONT_SLANT_UPRIGHT) name.append(" oblique");
        }
        return name.toString();
    }

    /**
     * The axes a glyph is drawn at: its font's, and those Android 15 sets for the weight and slant asked for as it
     * draws, which the font does not say.
     */
    private static TreeMap<String, Float> axes(PositionedGlyphs glyphs, int glyph) {
        TreeMap<String, Float> axes = new TreeMap<>();
        FontVariationAxis[] own = glyphs.getFont(glyph).getAxes();
        if (own != null) {
            for (FontVariationAxis axis : own) axes.put(axis.getTag(), axis.getStyleValue());
        }
        if (Build.VERSION.SDK_INT >= 35) {
            float weight = glyphs.getWeightOverride(glyph), italic = glyphs.getItalicOverride(glyph);
            if (weight != PositionedGlyphs.NO_OVERRIDE) axes.put("wght", weight);
            if (italic != PositionedGlyphs.NO_OVERRIDE) axes.put("ital", italic);
        }
        return axes;
    }

    /**
     * The font {@code system}, the system's at a weight and style, falls back to for Chinese, Japanese or Korean text
     * in {@code languages}, as a family of its own; null when it has none.
     */
    static FontFamily cjk(Typeface system, LocaleList languages) {
        TextPaint paint = TextLayouts.textPaint(new TextPaint());
        paint.setTypeface(system);
        paint.setTextLocales(languages);
        String sample = sample(languages);
        PositionedGlyphs glyphs =
                TextRunShaper.shapeTextRun(sample, 0, sample.length(), 0, sample.length(), 0, 0, false, paint);
        if (glyphs.glyphCount() == 0 || glyphs.getGlyphId(0) == 0) return null;
        Font font = glyphs.getFont(0);
        if (Build.VERSION.SDK_INT < 35) return new FontFamily.Builder(font).build();
        float weight = glyphs.getWeightOverride(0), italic = glyphs.getItalicOverride(0);
        boolean weighed = weight != PositionedGlyphs.NO_OVERRIDE, slanted = italic != PositionedGlyphs.NO_OVERRIDE;
        if (!weighed && !slanted) return new FontFamily.Builder(font).build();
        // The settings belong to the system's family and stay behind with it: a font that has them itself.
        TreeMap<String, Float> axes = axes(glyphs, 0);
        FontVariationAxis[] settings = new FontVariationAxis[axes.size()];
        int i = 0;
        for (Map.Entry<String, Float> axis : axes.entrySet()) {
            settings[i++] = new FontVariationAxis(axis.getKey(), axis.getValue());
        }
        Font.Builder builder = new Font.Builder(font).setFontVariationSettings(settings);
        if (weighed) builder.setWeight(Math.max(1, Math.min(1000, Math.round(weight))));
        if (slanted) builder.setSlant(italic > 0 ? FontStyle.FONT_SLANT_ITALIC : FontStyle.FONT_SLANT_UPRIGHT);
        try {
            return new FontFamily.Builder(builder.build()).build();
        } catch (IOException e) {
            return null;
        }
    }

    /**
     * {@code nsh_core::script::cjk_sample} of the first of {@code languages} that is Chinese, Japanese or Korean: a
     * character every font for that language has. Without one, an ideograph, which Android has a font of its own for.
     */
    private static String sample(LocaleList languages) {
        for (int i = 0; i < languages.size(); i++) {
            switch (languages.get(i).getLanguage()) {
                case "zh": return "\u6C38";
                case "ja": return "\u3042";
                case "ko": return "\uD55C";
                default: break;
            }
        }
        return "\u6C38";
    }
}
