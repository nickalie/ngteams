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
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import com.nickalie.ngteams.core.ffi.Config
import com.nickalie.ngteams.core.ffi.FirstRunChoices
import com.nickalie.ngteams.core.ffi.FirstRunStatus
import com.nickalie.ngteams.core.ffi.Mobile
import com.nickalie.ngteams.core.ffi.MobileException
import com.nickalie.ngteams.core.ffi.ThemeRecord
import com.nickalie.ngteams.ui.start.StartScreen
import com.nickalie.ngteams.ui.theme.NgTeamsTheme
import com.nickalie.ngteams.ui.theme.defaultTheme
import com.nickalie.ngteams.update.AppUpdate
import com.nickalie.ngteams.update.UpdatePrompt
import com.nickalie.ngteams.update.appUpdate
import kotlinx.coroutines.launch
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock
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
        val update = appUpdate(this)
        update?.check()
        setContent { App(mobile, update) }
    }
}

/**
 * The app over [mobile]: the saved theme, or the default one of the system mode until the facade answers. [update] is
 * the self-update of the `github` build, if it is on.
 */
@Composable
fun App(
    mobile: Mobile,
    update: AppUpdate? = null,
) {
    FacadeTheme(mobile::activeTheme) {
        Start(mobile::firstRun, mobile::chooseFirstRun, mobile::confirmFirstRun)
        update?.let { UpdatePrompt(it) }
    }
}

/**
 * The start screen over the first run of the facade: [firstRun] reads it, [choose] saves each change of a switch (so a
 * new activity shows the switches as the user left them), [confirm] saves the choices and the confirmation. The calls
 * go one after the other, in the order of the clicks. A change or a confirmation that the facade refuses keeps the
 * screen, with a line that says so.
 */
@Composable
fun Start(
    firstRun: suspend () -> FirstRunStatus,
    choose: suspend (FirstRunChoices) -> Unit,
    confirm: suspend (FirstRunChoices) -> Unit,
    modifier: Modifier = Modifier,
) {
    var status: FirstRunStatus? by remember { mutableStateOf(null) }
    var unsaved by remember { mutableStateOf(false) }
    val scope = rememberCoroutineScope()
    val inOrder = remember { Mutex() }
    LaunchedEffect(firstRun) { status = firstRun() }

    fun save(
        choices: FirstRunChoices,
        call: suspend (FirstRunChoices) -> Unit,
        saved: () -> Unit = {},
    ) {
        scope.launch {
            inOrder.withLock {
                unsaved =
                    try {
                        call(choices)
                        saved()
                        false
                    } catch (_: MobileException) {
                        true
                    }
            }
        }
    }
    StartScreen(
        status = status,
        onChoose = { choices -> save(choices, choose) },
        onConfirm = { choices ->
            save(choices, confirm) { status = status?.copy(confirmed = true, choices = choices) }
        },
        modifier = modifier,
        unsaved = unsaved,
    )
}

/** [content] in the theme that [activeTheme] gives for the system mode, and in the default one until it answers. */
@Composable
fun FacadeTheme(
    activeTheme: suspend (systemDark: Boolean) -> ThemeRecord,
    content: @Composable () -> Unit,
) {
    val systemDark = isSystemInDarkTheme()
    var theme: ThemeRecord by remember(systemDark) { mutableStateOf(defaultTheme(systemDark)) }
    LaunchedEffect(activeTheme, systemDark) { theme = activeTheme(systemDark) }
    NgTeamsTheme(theme, content)
}
