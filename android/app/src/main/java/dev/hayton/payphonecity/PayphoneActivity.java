package dev.hayton.payphonecity;

import android.app.NativeActivity;
import android.content.ActivityNotFoundException;
import android.content.ContentResolver;
import android.content.Intent;
import android.database.Cursor;
import android.hardware.input.InputManager;
import android.net.Uri;
import android.os.Build;
import android.os.Bundle;
import android.provider.DocumentsContract;
import android.provider.OpenableColumns;
import android.view.KeyEvent;
import android.view.MotionEvent;
import android.view.View;
import android.view.Window;
import android.view.WindowInsets;
import android.view.WindowInsetsController;
import android.view.WindowManager;

import java.io.File;
import java.io.FileOutputStream;
import java.io.IOException;
import java.io.InputStream;
import java.io.OutputStream;
import java.util.ArrayList;
import java.util.List;

/**
 * The game's activity: Android's NativeActivity, which runs libppc_android.so
 * (crates/ppc-android), with what needs Java:
 * <ul>
 * <li>immersive mode: the status and navigation bars stay hidden until swiped
 * in, and the screen stays on while the game is in front;</li>
 * <li>the system file picker for the player's own game files
 * ({@link #pickPack}), copied into the app's storage;</li>
 * <li>gamepads and their rumble ({@link Pads}).</li>
 * </ul>
 */
public class PayphoneActivity extends NativeActivity {
    private static final int PICK_ARCHIVE = 0x5050;
    private static final int PICK_FOLDER = 0x5051;

    static {
        // NativeActivity loads the library itself, outside Java's view: load
        // it here too, so the native methods below resolve.
        System.loadLibrary("ppc_android");
    }

    /** A copy is under way: progress 0..1, or below 0 when unknown. */
    private static native void nativeProgress(String message, float progress);

    /** The copy at {@code path} is done. */
    private static native void nativePicked(String path);

    /** The pick or copy failed; an empty message means it was cancelled. */
    private static native void nativeFailed(String message);

    /** A pad button went down or up. */
    static native void nativePadKey(int device, boolean vibrates, int keyCode, boolean down);

    /** A pad's sticks (+y down), triggers (0..1) and hat moved. */
    static native void nativePadAxes(int device, boolean vibrates, float lx, float ly,
            float rx, float ry, float lt, float rt, float hatX, float hatY);

    /** A pad was unplugged. */
    static native void nativePadGone(int device);

    private final Pads pads = new Pads();

    /** Where the pick in progress is copied to. */
    private volatile String pickDest;

    @Override
    protected void onCreate(Bundle savedInstanceState) {
        super.onCreate(savedInstanceState);
        getWindow().addFlags(WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON);
        hideSystemBars();
        getSystemService(InputManager.class).registerInputDeviceListener(pads, null);
    }

    @Override
    protected void onDestroy() {
        getSystemService(InputManager.class).unregisterInputDeviceListener(pads);
        super.onDestroy();
    }

    // The game leaves pad input unhandled (see Pads), so it arrives here.
    @Override
    public boolean dispatchGenericMotionEvent(MotionEvent event) {
        return pads.motion(event) || super.dispatchGenericMotionEvent(event);
    }

    @Override
    public boolean dispatchKeyEvent(KeyEvent event) {
        return pads.key(event) || super.dispatchKeyEvent(event);
    }

    /** Rumble a pad; see {@link Pads#rumble}. Called from the game's thread. */
    public void padRumble(int device, int ms, int strong, int weak) {
        Pads.rumble(device, ms, strong, weak);
    }

    /** Open an HTTP(S) link in the device's browser. Called from the game's thread. */
    public void openUrl(final String url) {
        runOnUiThread(() -> {
            try {
                startActivity(new Intent(Intent.ACTION_VIEW, Uri.parse(url)));
            } catch (ActivityNotFoundException ignored) {
            }
        });
    }

    @Override
    public void onWindowFocusChanged(boolean hasFocus) {
        super.onWindowFocusChanged(hasFocus);
        if (hasFocus) {
            hideSystemBars();
        }
    }

    @SuppressWarnings("deprecation")
    private void hideSystemBars() {
        Window window = getWindow();
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) {
            window.setDecorFitsSystemWindows(false);
            WindowInsetsController controller = window.getInsetsController();
            if (controller != null) {
                controller.hide(WindowInsets.Type.systemBars());
                controller.setSystemBarsBehavior(
                        WindowInsetsController.BEHAVIOR_SHOW_TRANSIENT_BARS_BY_SWIPE);
            }
        } else {
            window.getDecorView().setSystemUiVisibility(
                    View.SYSTEM_UI_FLAG_IMMERSIVE_STICKY
                            | View.SYSTEM_UI_FLAG_FULLSCREEN
                            | View.SYSTEM_UI_FLAG_HIDE_NAVIGATION
                            | View.SYSTEM_UI_FLAG_LAYOUT_STABLE
                            | View.SYSTEM_UI_FLAG_LAYOUT_HIDE_NAVIGATION
                            | View.SYSTEM_UI_FLAG_LAYOUT_FULLSCREEN);
        }
    }

    /**
     * Let the player pick a .zip/.rar or (with {@code folder}) a folder of
     * game files, and copy it into {@code dest}. Called from the game's
     * thread; returns at once, and the result comes back through the native
     * methods above.
     */
    public void pickPack(final boolean folder, final String dest) {
        runOnUiThread(() -> {
            pickDest = dest;
            Intent intent;
            if (folder) {
                intent = new Intent(Intent.ACTION_OPEN_DOCUMENT_TREE);
            } else {
                intent = new Intent(Intent.ACTION_OPEN_DOCUMENT);
                intent.addCategory(Intent.CATEGORY_OPENABLE);
                intent.setType("*/*");
                intent.putExtra(Intent.EXTRA_MIME_TYPES, new String[] {
                        "application/zip",
                        "application/x-zip-compressed",
                        "application/vnd.rar",
                        "application/x-rar-compressed",
                        "application/octet-stream",
                });
            }
            try {
                startActivityForResult(intent, folder ? PICK_FOLDER : PICK_ARCHIVE);
            } catch (ActivityNotFoundException e) {
                nativeFailed("This device has no file picker.");
            }
        });
    }

    @Override
    @SuppressWarnings("deprecation")
    protected void onActivityResult(int requestCode, int resultCode, Intent data) {
        super.onActivityResult(requestCode, resultCode, data);
        if (requestCode != PICK_ARCHIVE && requestCode != PICK_FOLDER) {
            return;
        }
        final Uri uri = data == null ? null : data.getData();
        final String dest = pickDest;
        if (resultCode != RESULT_OK || uri == null || dest == null) {
            nativeFailed("");
            return;
        }
        final boolean folder = requestCode == PICK_FOLDER;
        new Thread(() -> {
            File out = null;
            try {
                Copy copy = new Copy(getContentResolver());
                out = folder ? copy.tree(uri, new File(dest)) : copy.file(uri, new File(dest));
                nativePicked(out.getAbsolutePath());
            } catch (Exception e) {
                if (out != null) {
                    delete(out);
                }
                String why = e.getMessage();
                nativeFailed("Could not copy that: " + (why == null ? e.toString() : why));
            }
        }, "pack-copy").start();
    }

    private static void delete(File f) {
        File[] children = f.listFiles();
        if (children != null) {
            for (File c : children) {
                delete(c);
            }
        }
        //noinspection ResultOfMethodCallIgnored
        f.delete();
    }

    /** One file or folder tree copied out of the picker's provider. */
    private static final class Copy {
        private final ContentResolver resolver;
        private final byte[] buffer = new byte[1 << 20];
        private long total = -1;
        private long done;
        private float lastShown = -2;
        private String label = "";

        Copy(ContentResolver resolver) {
            this.resolver = resolver;
        }

        /** Copy the document {@code uri} into {@code dir}. */
        File file(Uri uri, File dir) throws IOException {
            String name = "pack.zip";
            try (Cursor c = resolver.query(uri,
                    new String[] {OpenableColumns.DISPLAY_NAME, OpenableColumns.SIZE},
                    null, null, null)) {
                if (c != null && c.moveToFirst()) {
                    if (!c.isNull(0)) {
                        name = c.getString(0);
                    }
                    if (!c.isNull(1)) {
                        total = c.getLong(1);
                    }
                }
            }
            // Picked before: the copy is already here.
            File same = new File(dir, safe(name));
            if (total >= 0 && same.isFile() && same.length() == total) {
                return same;
            }
            File out = unique(dir, safe(name));
            label = "Copying " + out.getName();
            stream(uri, out);
            return out;
        }

        /** Copy the folder tree {@code tree} into a new folder in {@code dir}. */
        File tree(Uri tree, File dir) throws IOException {
            String rootId = DocumentsContract.getTreeDocumentId(tree);
            String name = "pack";
            Uri rootDoc = DocumentsContract.buildDocumentUriUsingTree(tree, rootId);
            try (Cursor c = resolver.query(rootDoc,
                    new String[] {DocumentsContract.Document.COLUMN_DISPLAY_NAME},
                    null, null, null)) {
                if (c != null && c.moveToFirst() && !c.isNull(0)) {
                    name = c.getString(0);
                }
            }
            List<Entry> files = new ArrayList<>();
            list(tree, rootId, "", files);
            total = 0;
            for (Entry e : files) {
                total += Math.max(0, e.size);
            }
            File out = unique(dir, safe(name));
            label = "Copying " + out.getName();
            for (Entry e : files) {
                File target = new File(out, e.path);
                File parent = target.getParentFile();
                if (parent != null && !parent.isDirectory() && !parent.mkdirs()) {
                    throw new IOException("cannot make " + parent);
                }
                stream(DocumentsContract.buildDocumentUriUsingTree(tree, e.id), target);
            }
            if (!out.isDirectory() && !out.mkdirs()) {
                throw new IOException("cannot make " + out);
            }
            return out;
        }

        private static final class Entry {
            final String id;
            final String path;
            final long size;

            Entry(String id, String path, long size) {
                this.id = id;
                this.path = path;
                this.size = size;
            }
        }

        private void list(Uri tree, String parentId, String prefix, List<Entry> out)
                throws IOException {
            Uri children = DocumentsContract.buildChildDocumentsUriUsingTree(tree, parentId);
            try (Cursor c = resolver.query(children, new String[] {
                    DocumentsContract.Document.COLUMN_DOCUMENT_ID,
                    DocumentsContract.Document.COLUMN_DISPLAY_NAME,
                    DocumentsContract.Document.COLUMN_MIME_TYPE,
                    DocumentsContract.Document.COLUMN_SIZE,
            }, null, null, null)) {
                if (c == null) {
                    throw new IOException("cannot list the folder");
                }
                while (c.moveToNext()) {
                    String id = c.getString(0);
                    String name = safe(c.getString(1));
                    String mime = c.getString(2);
                    long size = c.isNull(3) ? -1 : c.getLong(3);
                    String path = prefix.isEmpty() ? name : prefix + "/" + name;
                    if (DocumentsContract.Document.MIME_TYPE_DIR.equals(mime)) {
                        list(tree, id, path, out);
                    } else {
                        out.add(new Entry(id, path, size));
                    }
                }
            }
        }

        private void stream(Uri uri, File target) throws IOException {
            File part = new File(target.getPath() + ".part");
            try (InputStream in = resolver.openInputStream(uri);
                 OutputStream out = new FileOutputStream(part)) {
                if (in == null) {
                    throw new IOException("cannot open " + target.getName());
                }
                int n;
                while ((n = in.read(buffer)) > 0) {
                    out.write(buffer, 0, n);
                    done += n;
                    show();
                }
            } catch (IOException e) {
                //noinspection ResultOfMethodCallIgnored
                part.delete();
                throw e;
            }
            if (!part.renameTo(target)) {
                //noinspection ResultOfMethodCallIgnored
                part.delete();
                throw new IOException("cannot write " + target.getName());
            }
        }

        private void show() {
            float p = total > 0 ? Math.min(1f, (float) done / total) : -1f;
            if (p < 0 ? lastShown == -2 : p - lastShown >= 0.01f) {
                lastShown = p;
                nativeProgress(label, p);
            }
        }

        /** A file name with no path in it, and not hidden. */
        private static String safe(String name) {
            String s = name == null ? "" : name.replace('/', '_').replace('\0', '_').trim();
            while (s.startsWith(".")) {
                s = s.substring(1);
            }
            return s.isEmpty() ? "pack" : s;
        }

        /** {@code name} in {@code dir}, numbered if it is taken. */
        private static File unique(File dir, String name) {
            File f = new File(dir, name);
            if (!f.exists()) {
                return f;
            }
            int dot = name.lastIndexOf('.');
            String stem = dot > 0 ? name.substring(0, dot) : name;
            String ext = dot > 0 ? name.substring(dot) : "";
            for (int i = 2; ; i++) {
                f = new File(dir, stem + " (" + i + ")" + ext);
                if (!f.exists()) {
                    return f;
                }
            }
        }
    }
}
