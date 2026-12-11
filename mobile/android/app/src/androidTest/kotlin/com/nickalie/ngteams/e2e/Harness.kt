package com.nickalie.ngteams.e2e

import android.app.Activity
import android.app.Instrumentation
import android.content.Intent
import android.net.Uri
import android.util.Base64
import androidx.compose.ui.test.junit4.ComposeTestRule
import androidx.compose.ui.test.onAllNodesWithTag
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollTo
import androidx.compose.ui.test.performTextReplacement
import androidx.test.espresso.intent.Intents
import androidx.test.espresso.intent.Intents.intending
import androidx.test.espresso.intent.matcher.IntentMatchers.hasAction
import androidx.test.platform.app.InstrumentationRegistry
import com.nickalie.ngteams.core.ffi.Config
import com.nickalie.ngteams.core.ffi.Mobile
import com.nickalie.ngteams.core.ffi.Platform
import com.nickalie.ngteams.core.ffi.PlatformException
import java.io.File

/**
 * The synthetic services of scripts/android-e2e.sh, from its instrumentation arguments: the own server with its users,
 * the second own server with no administrator yet, and the PEM files of their certificate authorities (base64).
 */
object Harness {
    private val arguments get() = InstrumentationRegistry.getArguments()

    private fun argument(name: String): String =
        checkNotNull(arguments.getString(name)) { "no instrumentation argument $name (run scripts/android-e2e.sh)" }

    val ownOrigin get() = argument("ownOrigin")
    val caPem get() = argument("caPem")
    val newOrigin get() = argument("newOrigin")
    val newCaPem get() = argument("newCaPem")
    val setupCode get() = argument("setupCode")
    val user get() = argument("user")
    val peer get() = argument("peer")
    val changeUser get() = argument("changeUser")
    val password get() = String(Base64.decode(argument("passwordBase64"), Base64.DEFAULT))
    val historyTopic get() = String(Base64.decode(argument("historyTopicBase64"), Base64.DEFAULT))
    private val controlPort get() = argument("controlPort").toInt()
    val entraOrigin get() = argument("entraOrigin")
    val entraCaPem get() = String(Base64.decode(argument("entraCaPem"), Base64.DEFAULT))
    val msUser get() = argument("msUser")

    /**
     * Makes the peer act in its 1:1 chat with the user, through the control port of the harness: `send <text>`,
     * `picture <caption>` or `type`. It waits for the harness to answer `ok`.
     */
    fun peerDoes(action: String) {
        val answer = ask(action)
        check(answer == "ok") { "the harness did not do $action: $answer" }
    }

    /** How many connections reached the decoy port of the made-up Entra, off the bound of its sign-in page. */
    fun decoyHits(): Int {
        val answer = ask("decoy")
        return checkNotNull(answer?.removePrefix("ok ")?.toIntOrNull()) { "the harness did not count: $answer" }
    }

    /** Sends [action] to the control port and gives the answer line. */
    private fun ask(action: String): String? =
        java.util.concurrent.Executors.newSingleThreadExecutor().run {
            try {
                submit<String> {
                    java.net.Socket("127.0.0.1", controlPort).use { socket ->
                        socket.soTimeout = CONTROL_MILLIS
                        socket.getOutputStream().write("$action\n".toByteArray())
                        socket.getInputStream().bufferedReader().readLine()
                    }
                }.get()
            } finally {
                shutdown()
            }
        }
}

/** How long the harness may take to carry out an action of the peer. */
private const val CONTROL_MILLIS = 60_000

/** The facade of the app process: the activity started it, so this gives the same one. */
fun facade(): Mobile {
    val files = InstrumentationRegistry.getInstrumentation().targetContext.filesDir
    return Mobile.start(Config(files.absolutePath, File(files, "logs").absolutePath, Unused))
}

/** The facade ignores the config of a later start, and with it this platform. */
private object Unused : Platform {
    override fun seal(plain: ByteArray): ByteArray = throw PlatformException.Key("unused")

    override fun open(sealed: ByteArray): ByteArray = throw PlatformException.Key("unused")
}

/**
 * Picks the certificate authority [pemBase64] in the CA field, as the file [name]: the file picker of the system is
 * answered with a file in the cache of the app.
 */
fun ComposeTestRule.pickCa(
    pemBase64: String,
    name: String,
) {
    pickFile(Base64.decode(pemBase64, Base64.DEFAULT), name)
    waitForText(name)
}

/** The clicks on "Choose file" before a pick gives up. */
private const val PICK_TRIES = 3

/** How long a click on "Choose file" may take to open the picker. */
private const val PICKER_MILLIS = 5_000L

/** Whether the file picker of the system opened since `Intents.init`. */
private fun ComposeTestRule.pickerOpened(): Boolean =
    runCatching {
        waitUntil(PICKER_MILLIS) { Intents.getIntents().any { it.action == Intent.ACTION_OPEN_DOCUMENT } }
    }.isSuccess

/** Picks a file with [bytes] in the CA field, as the file [name], through the answered file picker of the system. */
fun ComposeTestRule.pickFile(
    bytes: ByteArray,
    name: String,
) {
    val context = InstrumentationRegistry.getInstrumentation().targetContext
    val file = File(context.cacheDir, name)
    file.writeBytes(bytes)
    Intents.init()
    try {
        val picked = Intent().setData(Uri.fromFile(file))
        intending(hasAction(Intent.ACTION_OPEN_DOCUMENT))
            .respondWith(Instrumentation.ActivityResult(Activity.RESULT_OK, picked))
        // a click while the keyboard moves the form can miss the button: click again until the picker opens
        repeat(PICK_TRIES) {
            onNodeWithTag("sign-in-ca-choose").performScrollTo().performClick()
            waitForIdle()
            if (pickerOpened()) return
        }
    } finally {
        Intents.release()
    }
}

/** The fields of the own-server sign-in form. */
private val OWN_FIELDS = setOf("server", "user", "password")

/** Chooses "Own server" on the sign-in form, if the form shows the choice (a new account on the sign-in form). */
fun ComposeTestRule.chooseOwn() {
    if (onAllNodesWithTag("sign-in-kind-own").fetchSemanticsNodes().isNotEmpty()) {
        onNodeWithTag("sign-in-kind-own").performScrollTo().performClick()
        waitForIdle()
    }
}

/** Waits for the sign-in form and shows its own-server form. */
fun ComposeTestRule.waitForOwnForm() {
    waitForTag("sign-in-send")
    chooseOwn()
    waitForTag("sign-in-server")
}

/** Types [text] into the field with the tag `sign-in-[field]`; an own-server field chooses "Own server" first. */
fun ComposeTestRule.type(
    field: String,
    text: String,
) {
    if (field in OWN_FIELDS) chooseOwn()
    onNodeWithTag("sign-in-$field").performScrollTo().performTextReplacement(text)
}

/** Fills the sign-in form for [user] on [origin], with the certificate authority [caPem] if it is set. */
fun ComposeTestRule.fillSignIn(
    origin: String,
    user: String,
    password: String,
    caPem: String? = Harness.caPem,
    caName: String = "harness-ca.pem",
) {
    waitForOwnForm()
    type("server", origin)
    if (caPem != null) pickCa(caPem, caName)
    type("user", user)
    type("password", password)
}

/** Clicks the button that sends the form. */
fun ComposeTestRule.send() {
    onNodeWithTag("sign-in-send").performScrollTo().performClick()
}

/** Signs [user] in on the own server of the harness, and waits for the accounts with [name] shown. */
fun ComposeTestRule.signIn(
    user: String,
    name: String,
) {
    fillSignIn(Harness.ownOrigin, user, Harness.password)
    send()
    waitForTag("accounts")
    waitForShown(name)
}
