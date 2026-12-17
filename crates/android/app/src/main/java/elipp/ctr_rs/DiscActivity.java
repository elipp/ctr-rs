package elipp.ctr_rs;

import android.app.Activity;
import android.content.Intent;
import android.os.Bundle;
import android.widget.Toast;

// The system's picker for the disc image, for the game's `android_disc.rs`, which has ended the
// game's process to show it: GameActivity's glue would block on the game while it is shown. In a
// process of its own (the manifest), so that it outlives that one. The picked document goes to
// `PrepareActivity` as its intent's data.
public class DiscActivity extends Activity {
    // Why the picker is shown again: the last picked document could not be read, or was not a disc.
    static final String WHY = "why";

    private static final int PICK = 1;

    @Override
    protected void onCreate(Bundle savedInstanceState) {
        super.onCreate(savedInstanceState);
        // (Recreated while the picker is up, e.g. after its process was stopped: it still is.)
        if (savedInstanceState != null) {
            return;
        }
        String why = getIntent().getStringExtra(WHY);
        String ask = "Choose your Crash Team Racing (USA) disc image (.bin, .iso or .chd)";
        Toast.makeText(this, why == null || why.isEmpty() ? ask : why + "\n\n" + ask,
                Toast.LENGTH_LONG).show();
        Intent pick = new Intent(Intent.ACTION_OPEN_DOCUMENT)
                .addCategory(Intent.CATEGORY_OPENABLE)
                // (The images have no MIME type of their own to filter by.)
                .setType("*/*")
                // Hides Drive and the like, whose documents come as pipes or as file descriptors
                // read through the provider app, which can fail partway.
                .putExtra(Intent.EXTRA_LOCAL_ONLY, true);
        startActivityForResult(pick, PICK);
    }

    @Override
    protected void onActivityResult(int requestCode, int resultCode, Intent data) {
        super.onActivityResult(requestCode, resultCode, data);
        if (requestCode != PICK) {
            return;
        }
        // Cancelled: no game without a disc.
        if (resultCode == RESULT_OK && data != null && data.getData() != null) {
            startActivity(new Intent(this, PrepareActivity.class)
                    .setData(data.getData())
                    .addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION));
        }
        finish();
    }
}
