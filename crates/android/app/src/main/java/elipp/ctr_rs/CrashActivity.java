package elipp.ctr_rs;

import android.app.Activity;
import android.app.AlertDialog;
import android.content.ClipData;
import android.content.ClipboardManager;
import android.content.Intent;
import android.os.Build;
import android.os.Bundle;
import android.widget.Toast;

import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.nio.file.Paths;

// The last run's crash log, for the game's `crash.rs`, which has ended the game's process to show
// it: native, as a game that crashes early never shows its own menu. In a process of its own (the
// manifest), so that it outlives that one, and without the game's library.
public class CrashActivity extends Activity {
    // The path of the log.
    static final String LOG = "log";

    @Override
    protected void onCreate(Bundle savedInstanceState) {
        super.onCreate(savedInstanceState);
        String text;
        try {
            text = new String(
                    Files.readAllBytes(Paths.get(getIntent().getStringExtra(LOG))),
                    StandardCharsets.UTF_8);
        } catch (Exception e) {
            text = "Could not read the crash log: " + e;
        }
        String log = text;
        AlertDialog dialog = new AlertDialog.Builder(
                        this, android.R.style.Theme_DeviceDefault_Dialog_Alert)
                .setTitle("ctr-rs crashed")
                .setMessage("The game crashed last time. Please copy the crash log and send it "
                        + "to the developer to help fix it.")
                // Set on show instead, so that copying doesn't close the dialog.
                .setPositiveButton("Copy crash log", null)
                .setNeutralButton("Start game",
                        (d, which) -> startActivity(new Intent(this, MainActivity.class)))
                .setNegativeButton("Close", null)
                .setOnDismissListener(d -> finish())
                .create();
        dialog.setOnShowListener(d -> dialog.getButton(AlertDialog.BUTTON_POSITIVE)
                .setOnClickListener(v -> copy(log)));
        dialog.show();
    }

    private void copy(String log) {
        ClipboardManager clipboard = (ClipboardManager) getSystemService(CLIPBOARD_SERVICE);
        clipboard.setPrimaryClip(ClipData.newPlainText("ctr-rs crash log", log));
        // From 13 on the system confirms a copy itself.
        if (Build.VERSION.SDK_INT < 33) {
            Toast.makeText(this, "Crash log copied", Toast.LENGTH_SHORT).show();
        }
    }
}
