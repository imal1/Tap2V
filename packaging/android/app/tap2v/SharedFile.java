package app.tap2v;

import android.content.*;
import android.database.*;
import android.net.Uri;
import android.os.ParcelFileDescriptor;
import android.provider.OpenableColumns;
import java.io.*;
import java.util.UUID;

// Only short-lived, explicit read grants to app-created copies are supported.
public final class SharedFile extends ContentProvider {
    private static File folder(Context context) {
        return new File(context.getCacheDir(), "outbound");
    }
    static Uri create(Context ctx, byte[] bytes, String mime) throws IOException {
        File dir = folder(ctx);
        if (!dir.isDirectory() && !dir.mkdirs())
            throw new IOException();
        File[] old = dir.listFiles();
        if (old != null)
            for (File f : old)
                if (System.currentTimeMillis() - f.lastModified() > 86400000L)
                    f.delete();
        String ext;
        switch (mime) {
            case "application/pdf":
                ext = "pdf";
                break;
            case "image/jpeg":
                ext = "jpg";
                break;
            case "image/png":
                ext = "png";
                break;
            case "image/webp":
                ext = "webp";
                break;
            case "image/gif":
                ext = "gif";
                break;
            default:
                ext = "bin";
        }
        File file = new File(dir, UUID.randomUUID() + "." + ext);
        try (FileOutputStream out = new FileOutputStream(file)) {
            out.write(bytes);
        }
        return new Uri.Builder()
            .scheme("content")
            .authority(ctx.getPackageName() + ".outbound")
            .appendPath(file.getName())
            .build();
    }
    private File resolve(Uri uri) {
        String name = uri.getLastPathSegment();
        if (uri.getPathSegments().size() != 1 || name == null
            || !name.matches("[0-9a-f-]{36}\\.(png|jpg|gif|webp|pdf|bin)"))
            throw new SecurityException();
        File file = new File(folder(getContext()), name);
        if (!file.isFile() || System.currentTimeMillis() - file.lastModified() > 86400000L)
            throw new SecurityException();
        return file;
    }
    @Override
    public boolean onCreate() {
        return true;
    }
    @Override
    public String getType(Uri uri) {
        String type = android.webkit.MimeTypeMap.getSingleton().getMimeTypeFromExtension(
            android.webkit.MimeTypeMap.getFileExtensionFromUrl(uri.toString()));
        return type != null ? type : "application/octet-stream";
    }
    @Override
    public ParcelFileDescriptor openFile(Uri uri, String mode) throws FileNotFoundException {
        if (!"r".equals(mode))
            throw new SecurityException();
        return ParcelFileDescriptor.open(resolve(uri), ParcelFileDescriptor.MODE_READ_ONLY);
    }
    @Override
    public Cursor query(Uri uri, String[] projection, String selection, String[] args, String order) {
        File file = resolve(uri);
        if (projection == null)
            projection = new String[] {OpenableColumns.DISPLAY_NAME, OpenableColumns.SIZE};
        MatrixCursor result = new MatrixCursor(projection);
        MatrixCursor.RowBuilder row = result.newRow();
        for (String col : projection)
            row.add(OpenableColumns.SIZE.equals(col)           ? file.length()
                    : OpenableColumns.DISPLAY_NAME.equals(col) ? file.getName()
                                                               : null);
        return result;
    }
    @Override
    public int delete(Uri u, String s, String[] a) {
        throw new UnsupportedOperationException();
    }
    @Override
    public int update(Uri u, ContentValues v, String s, String[] a) {
        throw new UnsupportedOperationException();
    }
    @Override
    public Uri insert(Uri u, ContentValues v) {
        throw new UnsupportedOperationException();
    }
}
