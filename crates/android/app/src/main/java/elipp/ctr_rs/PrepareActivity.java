package elipp.ctr_rs;

import android.app.Activity;
import android.content.Intent;
import android.database.Cursor;
import android.graphics.Color;
import android.net.Uri;
import android.os.Bundle;
import android.os.Handler;
import android.os.Looper;
import android.os.ParcelFileDescriptor;
import android.provider.OpenableColumns;
import android.util.Log;
import android.util.TypedValue;
import android.view.Gravity;
import android.widget.TextView;

import java.io.File;

// Makes the files of the picked disc image (`DiscActivity`) for the game's
// `android_prepare.rs`, showing how far it has got, then starts the game. Not in the game's
// process: there, GameActivity's glue blocks the UI thread until the game's thread takes the
// window, so nothing but the window's gray would show while this takes. In a process of its own
// (the manifest), which ends with it.
public class PrepareActivity extends Activity {
    // The picked document: `fd` (Rust's from then on), or -1 and why it could not be opened.
    private static native void discPicked(int fd, String name, String error);
    // Blocks until done: "" once all is made, or why the image should be asked for again. The
    // game's root is picked from the two folders as `paths.rs` picks it ("" for no external one).
    private static native String prepare(String external, String internal);
    // The step `prepare` is at.
    private static native String status();

    private final Handler handler = new Handler(Looper.getMainLooper());
    private TextView text;

    @Override
    protected void onCreate(Bundle savedInstanceState) {
        super.onCreate(savedInstanceState);
        text = new TextView(this);
        text.setGravity(Gravity.CENTER);
        text.setTextColor(Color.WHITE);
        text.setBackgroundColor(Color.BLACK);
        text.setTextSize(TypedValue.COMPLEX_UNIT_SP, 16);
        int pad = (int) TypedValue.applyDimension(
                TypedValue.COMPLEX_UNIT_DIP, 24, getResources().getDisplayMetrics());
        text.setPadding(pad, pad, pad, pad);
        text.setText("Starting...");
        setContentView(text);

        System.loadLibrary("ctr");
        Uri disc = getIntent().getData();
        if (disc != null) {
            handOverDisc(disc);
        }
        // GameActivity's `externalDataPath` and `internalDataPath`.
        File external = getExternalFilesDir(null);
        String externalPath = external != null ? external.getAbsolutePath() : "";
        String internalPath = getFilesDir().getAbsolutePath();
        // A stack as big as a native thread's: the 1 MB of a Java thread is too little for some
        // of what this runs.
        new Thread(null, () -> {
            String why;
            try {
                why = prepare(externalPath, internalPath);
            } catch (RuntimeException e) {
                why = String.valueOf(e.getMessage());
            }
            String result = why;
            handler.post(() -> done(result));
        }, "prepare", 64L << 20).start();
        poll();
    }

    private void poll() {
        if (isFinishing()) {
            return;
        }
        String now = status();
        if (!now.isEmpty()) {
            text.setText(now);
        }
        handler.postDelayed(this::poll, 100);
    }

    private void done(String why) {
        if (why.isEmpty()) {
            startActivity(new Intent(this, MainActivity.class));
        } else {
            startActivity(new Intent(this, DiscActivity.class).putExtra(DiscActivity.WHY, why));
        }
        finish();
        // The image and what was loaded from it stay with this process otherwise.
        System.exit(0);
    }

    private void handOverDisc(Uri disc) {
        String name = displayName(disc);
        try (ParcelFileDescriptor file = getContentResolver().openFileDescriptor(disc, "r")) {
            discPicked(file.detachFd(), name, "");
        } catch (Exception e) {
            discPicked(-1, name, String.valueOf(e.getMessage()));
        }
    }

    private String displayName(Uri document) {
        try (Cursor row = getContentResolver().query(
                document, new String[] {OpenableColumns.DISPLAY_NAME}, null, null, null)) {
            if (row != null && row.moveToFirst() && row.getString(0) != null) {
                return row.getString(0);
            }
        } catch (Exception e) {
            Log.w("ctr", "no name for " + document + ": " + e);
        }
        return document.getLastPathSegment();
    }

    // Nothing to go back to, and without this activity the process may be ended mid-way.
    @Override
    public void onBackPressed() {}
}
