package com.longbridge.nsh;

import android.app.Activity;
import android.content.ClipData;
import android.content.ClipDescription;
import android.content.ContentResolver;
import android.content.Context;
import android.content.ContextWrapper;
import android.content.Intent;
import android.database.Cursor;
import android.net.Uri;
import android.provider.OpenableColumns;
import android.util.Log;
import android.view.DragAndDropPermissions;
import android.view.DragEvent;
import android.view.View;
import android.view.ViewParent;
import android.webkit.MimeTypeMap;

import java.io.File;
import java.io.InputStream;
import java.util.ArrayList;
import java.util.List;

/**
 * Files and web links dragged in from other apps (`onFileDragEnter`,
 * `onFileDragLeave`, `onFileDrop`), as another app in split screen or a
 * freeform window drags them (`View.DRAG_FLAG_GLOBAL`), and text dragged in
 * from another app or from the app's own text (`onTextDrop`).
 *
 * <p>Which of them a drag is, only its data says, and Android opens that at
 * the drop. Its types do not tell: a text file has a text's, and a text may
 * come with types of its source's own. So the drop decides, by a paste's
 * rule for files ({@link #fileUris}), then by the web addresses it carries
 * beside its text ({@link #webLinks}).
 *
 * <p>A text drag goes to the inputs under it, which take text themselves;
 * where none is, the closest view around the drop that listens to text drops
 * and is enabled hears the text, and its HTML when the drag has some, as on
 * iOS. It has no enter or leave.
 *
 * <p>Android sends a drag's events to the views under it that took interest
 * when it started; the surface's view takes any drag of content, and its
 * inputs leave those with types other than text to it
 * ({@link #offersFiles}). Until its drop such a drag, and one whose types
 * tell of an address ({@link #offersAddress}), counts as files. Their
 * destination is the closest view under the drag, by the touch hit testing
 * ({@link TouchTracker#deepest}), that listens to `onFileDrop` and is enabled;
 * modals are windows of their own, outside this view. Moving between
 * destinations leaves one and enters the other; leaving the view, ending the
 * drag and dropping clear it.
 *
 * <p>Android opens a drag's data only at the drop, and only as content URIs
 * readable while the drop's permissions are held: the enter carries no URLs,
 * and the drop is delivered once each file is copied into the app's cache
 * (as the picker's paths are), as {@code file:} URLs with the provider's
 * names, so the names' MIME types hold. The destination hears its leave after
 * its drop, as on the other platforms.
 */
final class FileDrops implements View.OnDragListener {
    private static final String TAG = "nsh";

    private final Mounter mounter;
    private final View root;
    /** The destination under the drag, 0 when none. */
    private int target;
    /**
     * The drag in progress offers types other than text, or an address: it enters and leaves destinations as files
     * do.
     */
    private boolean files;
    /** That drag offers files, not addresses alone. How many only the drop tells: Android lists each type once. */
    private boolean uncounted;

    FileDrops(Mounter mounter, View root) {
        this.mounter = mounter;
        this.root = root;
    }

    /** Whether a drag offers content rather than text: text drags stay the inputs'. */
    static boolean offersFiles(ClipDescription description) {
        if (description == null) return false;
        for (int i = 0; i < description.getMimeTypeCount(); i++) {
            if (!description.getMimeType(i).startsWith("text/")) return true;
        }
        return false;
    }

    /**
     * Whether the types of a drag say that it carries an address, a file's or a link's: a URI
     * ({@code ClipData.newUri}, {@code newRawUri}), or the intent that opens a link, which browsers put beside its
     * text.
     */
    private static boolean offersAddress(ClipDescription description) {
        return description != null && (description.hasMimeType(ClipDescription.MIMETYPE_TEXT_URILIST)
                || description.hasMimeType(ClipDescription.MIMETYPE_TEXT_INTENT));
    }

    /** Whether a drag may hold files or text: any but one of intents alone. */
    private static boolean offersContent(ClipDescription description) {
        if (description == null) return false;
        for (int i = 0; i < description.getMimeTypeCount(); i++) {
            if (!ClipDescription.MIMETYPE_TEXT_INTENT.equals(description.getMimeType(i))) return true;
        }
        return false;
    }

    /** Whether a drag offers text (plain or HTML). */
    static boolean offersText(ClipDescription description) {
        return description != null && (description.hasMimeType(ClipDescription.MIMETYPE_TEXT_PLAIN)
                || description.hasMimeType(ClipDescription.MIMETYPE_TEXT_HTML));
    }

    @Override
    public boolean onDrag(View v, DragEvent e) {
        switch (e.getAction()) {
            case DragEvent.ACTION_DRAG_STARTED:
                uncounted = offersFiles(e.getClipDescription());
                files = uncounted || offersAddress(e.getClipDescription());
                return offersContent(e.getClipDescription());
            case DragEvent.ACTION_DRAG_ENTERED:
                return true;
            case DragEvent.ACTION_DRAG_LOCATION:
                setTarget(files ? targetAt(e.getX(), e.getY()) : 0, true);
                return true;
            case DragEvent.ACTION_DRAG_EXITED:
                setTarget(0, true);
                return true;
            case DragEvent.ACTION_DROP:
                return drop(e, e.getX(), e.getY());
            case DragEvent.ACTION_DRAG_ENDED:
                setTarget(0, true);
                files = false;
                uncounted = false;
                return true;
            default:
                return false;
        }
    }

    /** The destination at ({@code x}, {@code y}) of the root, 0 when none. */
    private int targetAt(float x, float y) {
        return targetAt(mounter, root, x, y);
    }

    /** The destination at ({@code x}, {@code y}) of {@code root}, 0 when none. */
    static int targetAt(Mounter mounter, View root, float x, float y) {
        for (View v = TouchTracker.deepest(root, x, y); v != null; ) {
            if (v instanceof Node) {
                int id = ((Node) v).nodeId();
                if (mounter.takesFileDrops(id)) return id;
            }
            if (v == root) break;
            ViewParent p = v.getParent();
            v = p instanceof View ? (View) p : null;
        }
        return 0;
    }

    /**
     * The view at ({@code x}, {@code y}) of the root that takes a drop without files: the closest that listens to what
     * the drag holds, {@code text}, a web {@code link} (as files) or both, or the input there, which text never goes
     * past. Null when none.
     */
    private View targetAt(float x, float y, boolean text, boolean link) {
        for (View v = TouchTracker.deepest(root, x, y); v != null; ) {
            if (text && v instanceof InputBox) return v;
            if (v instanceof Node) {
                int id = ((Node) v).nodeId();
                if ((text && mounter.takesTextDrops(id)) || (link && mounter.takesFileDrops(id))) return v;
            }
            if (v == root) break;
            ViewParent p = v.getParent();
            v = p instanceof View ? (View) p : null;
        }
        return null;
    }

    /** A drop of {@code e} at ({@code x}, {@code y}) of the root: whether a view there takes what it holds. */
    private boolean drop(DragEvent e, float x, float y) {
        List<Uri> uris = fileUris(e);
        List<String> links = webLinks(e.getClipData());
        if (!uris.isEmpty()) return dropFiles(e, uris, links, x, y);
        View target = targetAt(x, y, offersText(e.getClipDescription()), !links.isEmpty());
        int id = target != null ? ((Node) target).nodeId() : 0;
        // A view that takes both hears the link.
        if (id != 0 && !links.isEmpty() && mounter.takesFileDrops(id)) return dropLinks(id, links, x, y);
        setTarget(0, true);
        return target != null && dropText(target, e.getClipData(), x, y);
    }

    /**
     * A drop on the field of {@code box}, which took the drag for text by its types: true when it holds files (a
     * `.txt`) and the destination around the input takes them, as it does those with other types.
     */
    boolean dropOnInput(InputBox box, DragEvent e) {
        View field = box.edit;
        // A dialog is a window of its own, which takes no files.
        if (field.getRootView() != root.getRootView()) return false;
        List<Uri> uris = fileUris(e);
        if (uris.isEmpty()) return false;
        int[] from = new int[2], to = new int[2];
        field.getLocationInWindow(from);
        root.getLocationInWindow(to);
        return dropFiles(e, uris, webLinks(e.getClipData()), e.getX() + from[0] - to[0], e.getY() + from[1] - to[1]);
    }

    /**
     * The files {@code e} holds, by a paste's rule ({@code InputBox.pasted}): an item with a URI that can be opened
     * is a file, a text file too, unless the drag offers text and the item carries its own; an image is one even then.
     */
    private List<Uri> fileUris(DragEvent e) {
        List<Uri> uris = new ArrayList<>();
        ClipData clip = e.getClipData();
        if (clip == null) return uris;
        boolean text = offersText(e.getClipDescription());
        ContentResolver resolver = root.getContext().getContentResolver();
        for (int i = 0; i < clip.getItemCount(); i++) {
            ClipData.Item item = clip.getItemAt(i);
            Uri uri = item.getUri();
            if (uri == null || !opens(uri)) continue;
            if (!text || item.getText() == null || isImage(resolver, uri)) uris.add(uri);
        }
        return uris;
    }

    /**
     * The web addresses of {@code clip}'s items: an item's URI, or, when it has none, what the intent beside its text
     * opens, as browsers drag a link. An address that is only an item's text is no link.
     */
    private static List<String> webLinks(ClipData clip) {
        List<String> links = new ArrayList<>();
        if (clip == null) return links;
        for (int i = 0; i < clip.getItemCount(); i++) {
            ClipData.Item item = clip.getItemAt(i);
            Uri uri = item.getUri();
            Intent intent = item.getIntent();
            if (uri == null && intent != null) uri = intent.getData();
            if (uri == null) continue;
            String scheme = uri.getScheme(), host = uri.getHost();
            boolean web = "http".equalsIgnoreCase(scheme) || "https".equalsIgnoreCase(scheme);
            if (web && host != null && !host.isEmpty()) links.add(uri.toString());
        }
        return links;
    }

    /** Whether {@code uri} names content {@link ContentResolver} opens, and no web address. */
    private static boolean opens(Uri uri) {
        String scheme = uri.getScheme();
        return ContentResolver.SCHEME_CONTENT.equals(scheme) || ContentResolver.SCHEME_FILE.equals(scheme)
                || ContentResolver.SCHEME_ANDROID_RESOURCE.equals(scheme);
    }

    private static boolean isImage(ContentResolver resolver, Uri uri) {
        String type = resolver.getType(uri);
        return type != null && type.startsWith("image/");
    }

    /**
     * A drop on {@code target} of text TextView did not take: whether it takes it. Its plain text is each item's text,
     * or what its HTML reads as, joined by line breaks; its HTML the items' HTML, joined by {@code <br>}. Only text the
     * drag carries is read: an item that is a URI is no text here.
     */
    private boolean dropText(View target, ClipData clip, float x, float y) {
        if (clip == null) return false;
        StringBuilder plain = new StringBuilder(), html = new StringBuilder();
        for (int i = 0; i < clip.getItemCount(); i++) {
            ClipData.Item item = clip.getItemAt(i);
            CharSequence itemText = item.getText();
            String itemHtml = item.getHtmlText();
            if (itemText == null && itemHtml != null) itemText = android.text.Html.fromHtml(itemHtml, 0).toString();
            if (itemText == null) continue;
            if (plain.length() > 0) plain.append('\n');
            plain.append(itemText);
            if (itemHtml != null) {
                if (html.length() > 0) html.append("<br>");
                html.append(itemHtml);
            }
        }
        if (plain.length() == 0) return false;
        if (target instanceof InputBox) {
            int[] at = new int[2];
            root.getLocationInWindow(at);
            return ((InputBox) target).dropText(plain.toString(), x + at[0], y + at[1]);
        }
        mounter.textDrop(((Node) target).nodeId(), plain.toString(), html.toString(), x, y);
        return true;
    }

    /** Makes {@code id} the destination; {@code leave}: the previous one hears it left. */
    private void setTarget(int id, boolean leave) {
        if (id == target) return;
        int previous = target;
        target = id;
        if (leave && previous != 0 && mounter.wants(previous, Native.FILE_DRAG_LEAVE)) {
            mounter.event(previous, Native.FILE_DRAG_LEAVE);
        }
        if (id != 0 && mounter.wants(id, Native.FILE_DRAG_ENTER)) {
            mounter.fileDragEnter(id, uncounted);
        }
    }

    /**
     * A drop of the files {@code uris}, with the web {@code links} beside
     * them: whether a destination takes it. The files are copied away from
     * the main thread while the drop's permissions are held; the destination
     * then hears the drop and its leave.
     */
    private boolean dropFiles(DragEvent e, List<Uri> uris, List<String> links, float x, float y) {
        int id = targetAt(x, y);
        setTarget(id, true);
        if (id == 0) return false;
        // The drop's leave follows its delivery.
        target = 0;
        Context context = root.getContext();
        Activity activity = activity(context);
        DragAndDropPermissions permissions = activity != null ? activity.requestDragAndDropPermissions(e) : null;
        ContentResolver resolver = context.getContentResolver();
        File cache = context.getCacheDir();
        new Thread(() -> {
            List<String> dropped;
            try {
                dropped = copy(resolver, uris, cache);
            } finally {
                if (permissions != null) permissions.release();
            }
            dropped.addAll(links);
            root.post(() -> deliver(id, dropped, x, y));
        }, "nsh-file-drop").start();
        return true;
    }

    /** A drop of the web {@code links} alone on {@code id}, which hears the drop and its leave. */
    private boolean dropLinks(int id, List<String> links, float x, float y) {
        setTarget(id, true);
        target = 0;
        deliver(id, links, x, y);
        return true;
    }

    /**
     * The drop of {@code uris}, files' and links', at ({@code x}, {@code y}) of the root reaches {@code id}, then its
     * leave.
     */
    private void deliver(int id, List<String> uris, float x, float y) {
        // Removed or disabled meanwhile: no drop.
        if (!uris.isEmpty() && mounter.takesFileDrops(id)) {
            mounter.fileDrop(id, uris.toArray(new String[0]), x, y);
        }
        if (mounter.wants(id, Native.FILE_DRAG_LEAVE)) mounter.event(id, Native.FILE_DRAG_LEAVE);
    }

    /** App-owned copies of {@code uris}' contents, as {@code file:} URLs; those that cannot be read are left out. */
    private static List<String> copy(ContentResolver resolver, List<Uri> uris, File cache) {
        List<String> copied = new ArrayList<>();
        File directory = new File(cache, "nsh-dropped-" + java.util.UUID.randomUUID());
        if (!directory.mkdir()) {
            Log.w(TAG, "cannot create the dropped files' cache");
            return copied;
        }
        for (int i = 0; i < uris.size(); i++) {
            Uri uri = uris.get(i);
            if ("file".equals(uri.getScheme())) {
                copied.add(uri.toString());
                continue;
            }
            // Separate roots keep identical names from different providers.
            File parent = new File(directory, Integer.toString(i));
            File file = new File(parent, name(resolver, uri));
            try (InputStream in = resolver.openInputStream(uri)) {
                if (!parent.mkdir()) throw new java.io.IOException("cannot create the dropped file's folder");
                PickedPaths.copy(in, file);
                copied.add(Uri.fromFile(file).toString());
            } catch (Exception e) {
                Log.w(TAG, "cannot copy a dropped file", e);
            }
        }
        if (copied.isEmpty() && !directory.delete()) directory.deleteOnExit();
        return copied;
    }

    /**
     * The file name for {@code uri}'s copy: the provider's, with the extension
     * of its type when it has none, so that the URL's MIME type holds.
     * Provider names are untrusted path components.
     */
    private static String name(ContentResolver resolver, Uri uri) {
        String name = null;
        try (Cursor c = resolver.query(uri, new String[] {OpenableColumns.DISPLAY_NAME}, null, null, null)) {
            if (c != null && c.moveToFirst()) name = c.getString(0);
        } catch (Exception e) {
            // Some providers answer no queries.
        }
        if (name == null || name.isEmpty() || name.equals(".") || name.equals("..") || name.indexOf('/') >= 0
                || name.indexOf('\\') >= 0) {
            name = "file";
        }
        if (name.lastIndexOf('.') <= 0) {
            String type = resolver.getType(uri);
            String extension = type != null ? MimeTypeMap.getSingleton().getExtensionFromMimeType(type) : null;
            if (extension != null) name = name + "." + extension;
        }
        return name;
    }

    private static Activity activity(Context context) {
        while (context instanceof ContextWrapper) {
            if (context instanceof Activity) return (Activity) context;
            context = ((ContextWrapper) context).getBaseContext();
        }
        return null;
    }
}
