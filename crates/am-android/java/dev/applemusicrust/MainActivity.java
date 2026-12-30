package dev.applemusicrust;

import android.app.NativeActivity;
import android.content.Intent;
import android.os.Build;
import android.os.Bundle;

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
        stopService(new Intent(this, PlaybackService.class));
        super.onDestroy();
    }
}
