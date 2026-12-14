package dev.hayton.payphonecity;

import android.hardware.input.InputManager;
import android.os.Build;
import android.os.CombinedVibration;
import android.os.VibrationEffect;
import android.os.Vibrator;
import android.os.VibratorManager;
import android.util.SparseBooleanArray;
import android.view.InputDevice;
import android.view.KeyEvent;
import android.view.MotionEvent;

/**
 * Gamepads, read here because the game's own pad library has no Android
 * support. The game's winit is patched (patches/winit+0.30.13.patch) to leave
 * pad input unhandled, so Android passes it on to the activity, which hands
 * it here; this sends it to the game (crates/ppc-android/src/pad.rs). The
 * choice of what is pad input matches that patch: keep the two in step.
 */
final class Pads implements InputManager.InputDeviceListener {
    /** Whether each pad seen so far can rumble, by device id. UI thread only. */
    private final SparseBooleanArray vibrates = new SparseBooleanArray();

    private static boolean has(int source, int flags) {
        return (source & flags) == flags;
    }

    /** A stick, trigger or hat moving. */
    static boolean isPadMotion(MotionEvent e) {
        return has(e.getSource(), InputDevice.SOURCE_JOYSTICK);
    }

    /** A pad button, or a pad's D-pad. */
    static boolean isPadKey(KeyEvent e) {
        int code = e.getKeyCode();
        if (KeyEvent.isGamepadButton(code)) {
            return true;
        }
        int source = e.getSource();
        return code >= KeyEvent.KEYCODE_DPAD_UP && code <= KeyEvent.KEYCODE_DPAD_CENTER
                && (has(source, InputDevice.SOURCE_GAMEPAD)
                        || has(source, InputDevice.SOURCE_JOYSTICK));
    }

    /** Pass on a pad's motion. Returns whether it was one. */
    boolean motion(MotionEvent e) {
        if (!isPadMotion(e)) {
            return false;
        }
        if (e.getAction() != MotionEvent.ACTION_MOVE) {
            return true;
        }
        InputDevice device = e.getDevice();
        // Most pads put the right stick on Z/RZ; some on RX/RY.
        boolean z = device == null
                || device.getMotionRange(MotionEvent.AXIS_Z, e.getSource()) != null;
        PayphoneActivity.nativePadAxes(
                e.getDeviceId(),
                vibrates(device),
                e.getAxisValue(MotionEvent.AXIS_X),
                e.getAxisValue(MotionEvent.AXIS_Y),
                e.getAxisValue(z ? MotionEvent.AXIS_Z : MotionEvent.AXIS_RX),
                e.getAxisValue(z ? MotionEvent.AXIS_RZ : MotionEvent.AXIS_RY),
                Math.max(e.getAxisValue(MotionEvent.AXIS_LTRIGGER),
                        e.getAxisValue(MotionEvent.AXIS_BRAKE)),
                Math.max(e.getAxisValue(MotionEvent.AXIS_RTRIGGER),
                        e.getAxisValue(MotionEvent.AXIS_GAS)),
                e.getAxisValue(MotionEvent.AXIS_HAT_X),
                e.getAxisValue(MotionEvent.AXIS_HAT_Y));
        return true;
    }

    /** Pass on a pad button. Returns whether it was one. */
    boolean key(KeyEvent e) {
        if (!isPadKey(e)) {
            return false;
        }
        int action = e.getAction();
        if (action == KeyEvent.ACTION_DOWN && e.getRepeatCount() == 0) {
            PayphoneActivity.nativePadKey(
                    e.getDeviceId(), vibrates(e.getDevice()), e.getKeyCode(), true);
        } else if (action == KeyEvent.ACTION_UP) {
            PayphoneActivity.nativePadKey(
                    e.getDeviceId(), vibrates(e.getDevice()), e.getKeyCode(), false);
        }
        return true;
    }

    @SuppressWarnings("deprecation") // InputDevice.getVibrator, before Android 12
    private boolean vibrates(InputDevice device) {
        if (device == null) {
            return false;
        }
        int at = vibrates.indexOfKey(device.getId());
        if (at >= 0) {
            return vibrates.valueAt(at);
        }
        boolean can;
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.S) {
            can = device.getVibratorManager().getVibratorIds().length > 0;
        } else {
            can = device.getVibrator().hasVibrator();
        }
        vibrates.put(device.getId(), can);
        return can;
    }

    /**
     * Rumble pad {@code device} for {@code ms}: {@code strong} on its first
     * (left, heavy) motor and {@code weak} on its second, each 0 (off) to
     * 255. A pad with one motor gets the stronger of the two.
     */
    @SuppressWarnings("deprecation") // InputDevice.getVibrator, before Android 12
    static void rumble(int device, int ms, int strong, int weak) {
        InputDevice pad = InputDevice.getDevice(device);
        if (pad == null) {
            return;
        }
        int both = Math.max(strong, weak);
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.S) {
            VibratorManager manager = pad.getVibratorManager();
            int[] ids = manager.getVibratorIds();
            if (ids.length == 0 || both == 0) {
                return;
            }
            CombinedVibration.ParallelCombination motors = CombinedVibration.startParallel();
            if (ids.length == 1) {
                motors.addVibrator(ids[0], VibrationEffect.createOneShot(ms, both));
            } else {
                if (strong > 0) {
                    motors.addVibrator(ids[0], VibrationEffect.createOneShot(ms, strong));
                }
                if (weak > 0) {
                    motors.addVibrator(ids[1], VibrationEffect.createOneShot(ms, weak));
                }
            }
            manager.vibrate(motors.combine());
        } else {
            Vibrator vibrator = pad.getVibrator();
            if (!vibrator.hasVibrator() || both == 0) {
                return;
            }
            vibrator.vibrate(VibrationEffect.createOneShot(ms,
                    vibrator.hasAmplitudeControl() ? both : VibrationEffect.DEFAULT_AMPLITUDE));
        }
    }

    @Override
    public void onInputDeviceAdded(int deviceId) {
    }

    @Override
    public void onInputDeviceChanged(int deviceId) {
        vibrates.delete(deviceId);
    }

    @Override
    public void onInputDeviceRemoved(int deviceId) {
        vibrates.delete(deviceId);
        PayphoneActivity.nativePadGone(deviceId);
    }
}
