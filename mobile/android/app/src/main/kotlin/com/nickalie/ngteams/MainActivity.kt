package com.nickalie.ngteams

import android.os.Bundle
import androidx.activity.ComponentActivity
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import androidx.compose.foundation.isSystemInDarkTheme
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import com.nickalie.ngteams.core.ffi.Config
import com.nickalie.ngteams.core.ffi.Mobile
import com.nickalie.ngteams.core.ffi.ThemeRecord
import com.nickalie.ngteams.ui.start.StartScreen
import com.nickalie.ngteams.ui.theme.NgTeamsTheme
import com.nickalie.ngteams.ui.theme.defaultTheme
import java.io.File

class MainActivity : ComponentActivity() {
    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        enableEdgeToEdge()
        val mobile =
            Mobile.start(
                Config(
                    filesDir = filesDir.absolutePath,
                    logDir = File(filesDir, "logs").absolutePath,
                    platform = NoKeyPlatform,
                ),
            )
        setContent { App(mobile) }
    }
}

/** The app over [mobile]: the saved theme, or the default one of the system mode until the facade answers. */
@Composable
fun App(mobile: Mobile) {
    val systemDark = isSystemInDarkTheme()
    var theme: ThemeRecord by remember(systemDark) { mutableStateOf(defaultTheme(systemDark)) }
    LaunchedEffect(mobile, systemDark) { theme = mobile.activeTheme(systemDark) }
    NgTeamsTheme(theme) {
        StartScreen()
    }
}
