package com.nickalie.ngteams.ui.signin

import android.content.Context
import android.content.Intent
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.safeDrawing
import androidx.compose.foundation.layout.windowInsetsPadding
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import com.nickalie.ngteams.R
import com.nickalie.ngteams.core.ffi.MicrosoftSignInInterface
import com.nickalie.ngteams.core.ffi.SignInPage
import com.nickalie.ngteams.ui.common.Glyphs
import java.util.UUID
import java.util.concurrent.ConcurrentHashMap

/** A Microsoft sign-in whose page shows: the facade's sign-in and its page. */
class OpenPage(
    val signIn: MicrosoftSignInInterface,
    val page: SignInPage,
)

/**
 * The pages of the Microsoft sign-ins that run in this process, for [SignInActivity]: the activity gets the id of its
 * page in its intent. A new process has none, so an activity of an old process closes at once.
 */
object SignInPages {
    private val open = ConcurrentHashMap<String, OpenPage>()

    fun put(page: OpenPage): String = UUID.randomUUID().toString().also { open[it] = page }

    fun get(id: String?): OpenPage? = id?.let(open::get)

    fun remove(id: String?) {
        id?.let(open::remove)
    }

    fun none(): Boolean = open.isEmpty()
}

/** Shows the page of a Microsoft sign-in: the app's [SignInActivity]. Tests give their own. */
fun interface PageWindows {
    fun show(page: OpenPage)
}

/** The extra of the intent of [SignInActivity]: the id of its page in [SignInPages]. */
const val EXTRA_PAGE = "com.nickalie.ngteams.sign-in-page"

/** Opens [SignInActivity] for each page, from the context of the app. */
class ActivityPages(
    private val context: Context,
) : PageWindows {
    override fun show(page: OpenPage) {
        val intent =
            Intent(context, SignInActivity::class.java)
                .putExtra(EXTRA_PAGE, SignInPages.put(page))
                .addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
        context.startActivity(intent)
    }
}

/** What the window says over the page. */
sealed interface PageStatus {
    data object Loading : PageStatus

    data object Shown : PageStatus

    /** The page did not load, for [description] (the WebView's words for the error). */
    data class Failed(
        val description: String,
    ) : PageStatus
}

/**
 * The sign-in window of the desktop on a phone screen: its title "Sign in to Microsoft Teams" and a close button over
 * the page, and the line of the desktop while the page loads or after it did not load.
 */
@Composable
fun MicrosoftPageScreen(
    status: PageStatus,
    onClose: () -> Unit,
    modifier: Modifier = Modifier,
    page: @Composable () -> Unit,
) {
    val colors = MaterialTheme.colorScheme
    Column(
        modifier =
            modifier
                .fillMaxSize()
                .background(colors.background)
                .windowInsetsPadding(WindowInsets.safeDrawing)
                .testTag("ms-page"),
    ) {
        Row(
            modifier = Modifier.fillMaxWidth().padding(start = 16.dp, end = 4.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Text(
                text = stringResource(R.string.ms_page_title),
                style = MaterialTheme.typography.titleMedium,
                fontWeight = FontWeight.SemiBold,
                color = colors.onBackground,
                modifier = Modifier.weight(1f).testTag("ms-page-title"),
            )
            IconButton(onClick = onClose, modifier = Modifier.testTag("ms-page-close")) {
                Icon(
                    imageVector = Glyphs.X,
                    contentDescription = stringResource(R.string.ms_page_close),
                    tint = colors.onBackground,
                )
            }
        }
        HorizontalDivider(color = colors.outline)
        val line =
            when (status) {
                PageStatus.Loading -> stringResource(R.string.ms_page_loading)
                is PageStatus.Failed -> stringResource(R.string.ms_page_failed, status.description)
                PageStatus.Shown -> null
            }
        if (line != null) {
            Text(
                text = line,
                style = MaterialTheme.typography.bodyMedium,
                color = if (status is PageStatus.Failed) colors.error else colors.onBackground,
                modifier = Modifier.fillMaxWidth().padding(16.dp).testTag("ms-page-status"),
            )
        }
        Box(modifier = Modifier.fillMaxSize()) { page() }
    }
}
