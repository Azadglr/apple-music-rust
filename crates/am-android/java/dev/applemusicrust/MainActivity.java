package dev.applemusicrust;

import android.app.NativeActivity;
import android.content.Intent;
import android.os.Build;
import android.os.Process;
import android.util.Log;

/** The app is native: this only keeps it playing while another app is in front. */
public class MainActivity extends NativeActivity {
    @Override
    protected void onResume() {
        super.onResume();
        // Android allows this only while the app can be seen.
        Intent service = new Intent(this, PlaybackService.class);
        if (Build.VERSION.SDK_INT >= 26) {
            startForegroundService(service);
        }
    }

    @Override
    protected void onDestroy() {
        Log.i("AppleMusicRust", "activity destroyed, ending the process");
        stopService(new Intent(this, PlaybackService.class));
        // The native loop never hears of this and the system would wait for it
        // for ever, with a frozen screen. It can't start twice in one process
        // either, so a new activity needs a new one.
        Process.killProcess(Process.myPid());
        super.onDestroy();
    }
}
