package elipp.ctr_rs;

import android.content.Intent;
import android.database.Cursor;
import android.hardware.input.InputManager;
import android.net.Uri;
import android.os.Bundle;
import android.os.ParcelFileDescriptor;
import android.provider.OpenableColumns;
import android.util.Log;
import android.view.Display;
import android.view.InputDevice;
import android.view.KeyEvent;
import android.view.MotionEvent;
import android.view.View;
import android.view.WindowManager;

import androidx.core.view.WindowCompat;
import androidx.core.view.WindowInsetsCompat;
import androidx.core.view.WindowInsetsControllerCompat;

import com.google.androidgamesdk.GameActivity;

public class MainActivity extends GameActivity implements InputManager.InputDeviceListener {
    // The gamepads, for the game's `android_pad.rs`: gilrs has no Android backend, GameActivity's
    // glue drops all motion but the touchscreen's, and winit makes the buttons keys of no pad.
    // So they are taken here, before GameActivity sees them (it would make the D-pad arrow keys).
    // `descriptor` is the same each time the same pad connects; `id` is new each time.
    private static native void padConnected(
            int id, String descriptor, String name, int vendor, int product);
    private static native void padDisconnected(int id);
    private static native void padKey(int id, int code, boolean pressed);
    // NaN in `l2` and `hatX` for a pad without them: its triggers and D-pad are keys.
    private static native void padMotion(
            int id, float x, float y, float z, float rz, float l2, float r2, float hatX, float hatY);
    // How far up the on-screen keyboard reaches, in pixels, for the game's `android_keyboard.rs`:
    // the window is edge-to-edge (target SDK 35+), so the keyboard covers it rather than resizing it.
    private static native void keyboardInset(int bottom);
    // The disc image picked in `DiscActivity`, for the game's `android_disc.rs`: `fd` (the game's
    // from then on), or -1 and why it could not be opened (`error`, "" otherwise).
    private static native void discPicked(int fd, String name, String error);

    private InputManager inputManager;

    @Override
    protected void onCreate(Bundle savedInstanceState) {
        // The game starts in `super.onCreate`, and may look for the picked disc at once: it is
        // handed over before, so the library is loaded here already (GameActivity's load is then
        // a no-op).
        System.loadLibrary("ctr");
        Uri disc = getIntent().getData();
        if (disc != null) {
            handOverDisc(disc);
        }
        super.onCreate(savedInstanceState);
        inputManager = (InputManager) getSystemService(INPUT_SERVICE);
        inputManager.registerInputDeviceListener(this, null);
        for (int id : InputDevice.getDeviceIds()) {
            onInputDeviceAdded(id);
        }
        preferFastestMode();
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

    // From the game's thread (`android_disc.rs`), which ends this process once this returns.
    public void askForDisc(String why) {
        startActivity(new Intent(this, DiscActivity.class).putExtra(DiscActivity.WHY, why));
        finish();
    }

    // From the game's thread (`crash.rs`), which ends this process once this returns.
    public void showCrash(String log) {
        startActivity(new Intent(this, CrashActivity.class).putExtra(CrashActivity.LOG, log));
        finish();
    }

    // Without a preference the phone lowers the refresh rate for us (to 60 Hz on one that is at
    // 120 elsewhere), going by how often frames come: under vsync they never come faster than that.
    // (`getDefaultDisplay`, as `getDisplay` needs API 30.)
    @SuppressWarnings("deprecation")
    private void preferFastestMode() {
        Display display = getWindowManager().getDefaultDisplay();
        Display.Mode current = display.getMode();
        Display.Mode best = current;
        for (Display.Mode mode : display.getSupportedModes()) {
            if (mode.getPhysicalWidth() == current.getPhysicalWidth()
                    && mode.getPhysicalHeight() == current.getPhysicalHeight()
                    && mode.getRefreshRate() > best.getRefreshRate()) {
                best = mode;
            }
        }
        WindowManager.LayoutParams params = getWindow().getAttributes();
        params.preferredDisplayModeId = best.getModeId();
        getWindow().setAttributes(params);
        Log.i("ctr", "display mode: asked for " + best.getRefreshRate() + " Hz, was at "
                + current.getRefreshRate() + " Hz");
    }

    @Override
    protected void onDestroy() {
        inputManager.unregisterInputDeviceListener(this);
        super.onDestroy();
    }

    private static boolean isPad(InputDevice device) {
        if (device == null || device.isVirtual()) {
            return false;
        }
        int sources = device.getSources();
        return (sources & InputDevice.SOURCE_GAMEPAD) == InputDevice.SOURCE_GAMEPAD
                || (sources & InputDevice.SOURCE_JOYSTICK) == InputDevice.SOURCE_JOYSTICK;
    }

    @Override
    public void onInputDeviceAdded(int id) {
        InputDevice device = InputDevice.getDevice(id);
        if (isPad(device)) {
            padConnected(id, device.getDescriptor(), device.getName(), device.getVendorId(),
                    device.getProductId());
        }
    }

    // A pad gone is no longer an `InputDevice` to ask: the game ignores an id it doesn't know.
    @Override
    public void onInputDeviceRemoved(int id) {
        padDisconnected(id);
    }

    @Override
    public void onInputDeviceChanged(int id) {}

    private static boolean isPadKey(int code) {
        return KeyEvent.isGamepadButton(code)
                || code == KeyEvent.KEYCODE_DPAD_UP
                || code == KeyEvent.KEYCODE_DPAD_DOWN
                || code == KeyEvent.KEYCODE_DPAD_LEFT
                || code == KeyEvent.KEYCODE_DPAD_RIGHT;
    }

    @Override
    public boolean dispatchKeyEvent(KeyEvent event) {
        if (!isPadKey(event.getKeyCode()) || !isPad(event.getDevice())) {
            return super.dispatchKeyEvent(event);
        }
        int action = event.getAction();
        if (event.getRepeatCount() == 0
                && (action == KeyEvent.ACTION_DOWN || action == KeyEvent.ACTION_UP)) {
            padKey(event.getDeviceId(), event.getKeyCode(), action == KeyEvent.ACTION_DOWN);
        }
        return true;
    }

    @Override
    public boolean dispatchGenericMotionEvent(MotionEvent event) {
        InputDevice device = event.getDevice();
        if ((event.getSource() & InputDevice.SOURCE_JOYSTICK) != InputDevice.SOURCE_JOYSTICK
                || !isPad(device)) {
            return super.dispatchGenericMotionEvent(event);
        }
        if (event.getActionMasked() == MotionEvent.ACTION_MOVE) {
            int source = event.getSource();
            boolean triggers =
                    device.getMotionRange(MotionEvent.AXIS_LTRIGGER, source) != null
                            || device.getMotionRange(MotionEvent.AXIS_BRAKE, source) != null;
            boolean hat = device.getMotionRange(MotionEvent.AXIS_HAT_X, source) != null;
            // Some pads have their triggers as the brake and the gas.
            float l2 = Math.max(
                    event.getAxisValue(MotionEvent.AXIS_LTRIGGER),
                    event.getAxisValue(MotionEvent.AXIS_BRAKE));
            float r2 = Math.max(
                    event.getAxisValue(MotionEvent.AXIS_RTRIGGER),
                    event.getAxisValue(MotionEvent.AXIS_GAS));
            padMotion(
                    event.getDeviceId(),
                    event.getAxisValue(MotionEvent.AXIS_X),
                    event.getAxisValue(MotionEvent.AXIS_Y),
                    event.getAxisValue(MotionEvent.AXIS_Z),
                    event.getAxisValue(MotionEvent.AXIS_RZ),
                    triggers ? l2 : Float.NaN,
                    r2,
                    hat ? event.getAxisValue(MotionEvent.AXIS_HAT_X) : Float.NaN,
                    event.getAxisValue(MotionEvent.AXIS_HAT_Y));
        }
        return true;
    }

    // GameActivity's listener on its surface view.
    @Override
    public WindowInsetsCompat onApplyWindowInsets(View v, WindowInsetsCompat insets) {
        keyboardInset(insets.getInsets(WindowInsetsCompat.Type.ime()).bottom);
        return super.onApplyWindowInsets(v, insets);
    }

    // The bars come back on a swipe and whenever the window regains focus (a dialog, another
    // app): hidden again each time.
    @Override
    public void onWindowFocusChanged(boolean hasFocus) {
        super.onWindowFocusChanged(hasFocus);
        if (hasFocus) {
            View decor = getWindow().getDecorView();
            WindowInsetsControllerCompat bars = WindowCompat.getInsetsController(getWindow(), decor);
            bars.hide(WindowInsetsCompat.Type.systemBars());
            bars.setSystemBarsBehavior(
                    WindowInsetsControllerCompat.BEHAVIOR_SHOW_TRANSIENT_BARS_BY_SWIPE);
        }
    }
}
