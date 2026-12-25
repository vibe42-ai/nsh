package com.longbridge.nsh;

/**
 * Coverage for the size a covering image decodes at. Plain JDK, no Android APIs:
 *
 * <pre>
 * javac -d target/java-tests \
 *   crates/nsh-platform-android/java/com/longbridge/nsh/CoverDecode.java \
 *   crates/nsh-platform-android/tests/java/com/longbridge/nsh/CoverDecodeTest.java
 * java -cp target/java-tests com.longbridge.nsh.CoverDecodeTest
 * </pre>
 */
public final class CoverDecodeTest {
    public static void main(String[] args) {
        // A 780 × 5064 screenshot covering a 468 × 300 view fills its width: 468 / 780 of its height.
        check("a tall image covering a wide view decodes to fill its width",
                CoverDecode.side(468, 468, 300, 780, 5064) == 3039);
        check("an image not covering decodes to the view's longer side",
                CoverDecode.side(468, 0, 0, 780, 5064) == 468);
        check("an image of the view's shape decodes to the view's longer side",
                CoverDecode.side(468, 468, 300, 1560, 1000) == 468);
        check("a covering decode stops at the largest side",
                CoverDecode.side(468, 468, 300, 100, 90_000) == CoverDecode.MAX_SIDE);
        check("an image with no size decodes to the view's longer side",
                CoverDecode.side(468, 468, 300, 0, 0) == 468);

        check("the tall image is not downsampled below the view's width",
                CoverDecode.sample(780, 5064, 468, 468, 300) == 1);
        check("without covering the tall image is downsampled to the view's longer side",
                CoverDecode.sample(780, 5064, 468, 0, 0) == 8);
        check("an image larger than needed is still downsampled",
                CoverDecode.sample(3120, 2000, 468, 468, 300) == 4);
        int sample = CoverDecode.sample(100, 90_000, 468, 468, 300);
        check("a covering decode stays within the side limit", 90_000 / sample <= CoverDecode.MAX_SIDE);
        // Filling a 10 × 4000 view asks for 5000 × 4000 (80 MiB), past the byte limit.
        check("a covering decode stays within the byte limit", CoverDecode.sample(10_000, 8_000, 4_000, 10, 4_000) == 4);

        int[] exact = CoverDecode.size(780, 5064, 468, 468, 300);
        check("the tall image is scaled to exactly fill the view's width",
                exact[0] == 468 && exact[1] == 3039);
        check("an image not covering keeps its power-of-two size", CoverDecode.size(780, 5064, 468, 0, 0) == null);
        exact = CoverDecode.size(200, 1300, 468, 468, 300);
        check("a covering decode is never enlarged past the image", exact[0] == 200 && exact[1] == 1300);
        exact = CoverDecode.size(10_000, 8_000, 4_000, 10, 4_000);
        check("an exact covering decode stays within the byte limit",
                (long) exact[0] * exact[1] * 4 <= CoverDecode.MAX_BYTES && exact[0] >= 4_500);

        // A 24 × 24 icon drawn for a 42 pixel view, then shown twice as large.
        check("a vector image is drawn again for a larger view", CoverDecode.outgrown(42, 42, 0, 0, 84, 84, 84));
        check("a vector image keeps its drawing in a view no larger", !CoverDecode.outgrown(42, 42, 0, 0, 42, 42, 42));
        check("a downsampled image is decoded again for a larger view",
                CoverDecode.outgrown(390, 260, 1560, 1040, 780, 0, 0));
        check("an image with the pixels the larger view shows is not decoded again",
                !CoverDecode.outgrown(1560, 1040, 3120, 2080, 780, 0, 0));
        check("an image decoded at its own size is not decoded again",
                !CoverDecode.outgrown(200, 100, 200, 100, 780, 780, 390));
        check("a covering image that still fills the view is not decoded again",
                !CoverDecode.outgrown(300, 200, 1200, 800, 300, 300, 100));
        check("a covering image is decoded again for a view of another shape it no longer fills",
                CoverDecode.outgrown(300, 200, 1200, 800, 300, 100, 300));

        System.out.println("CoverDecodeTest: PASS");
    }

    private static void check(String name, boolean ok) {
        if (!ok) throw new AssertionError(name);
    }
}
