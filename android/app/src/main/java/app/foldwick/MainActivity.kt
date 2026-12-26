package app.foldwick

import android.Manifest
import android.content.ActivityNotFoundException
import android.content.ClipData
import android.content.Intent
import android.content.pm.PackageManager
import android.net.Uri
import android.os.Build
import android.os.Bundle
import android.os.Environment
import android.provider.Settings
import android.webkit.MimeTypeMap
import androidx.activity.ComponentActivity
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import androidx.activity.result.contract.ActivityResultContracts
import androidx.activity.viewModels
import androidx.compose.foundation.isSystemInDarkTheme
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.darkColorScheme
import androidx.compose.material3.dynamicDarkColorScheme
import androidx.compose.material3.dynamicLightColorScheme
import androidx.compose.material3.lightColorScheme
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.graphics.Color
import androidx.core.content.FileProvider
import java.io.File

class MainActivity : ComponentActivity() {

	private val Browser by viewModels<Browser>()
	private var IsAllowed by mutableStateOf(false)
	private val PermissionRequest = registerForActivityResult(ActivityResultContracts.RequestMultiplePermissions()) { updateAccess() }

	override fun onCreate(savedInstanceState: Bundle?) {

		super.onCreate(savedInstanceState)
		enableEdgeToEdge()

		setContent {

			val IsDark = isSystemInDarkTheme()

			val Colors = when {
				Build.VERSION.SDK_INT >= 31 -> if (IsDark) dynamicDarkColorScheme(this) else dynamicLightColorScheme(this)
				IsDark -> darkColorScheme(primary = Color(0xFF2DD4BF), secondaryContainer = Color(0xFF0F4F4A))
				else -> lightColorScheme(primary = Color(0xFF0F766E), secondaryContainer = Color(0xFFCCF3EC))
			}

			MaterialTheme(colorScheme = Colors) {
				if (IsAllowed) BrowserScreen(Browser, ::openFile, ::share) else AccessScreen(::requestAccess)
			}

		}

	}

	override fun onResume() {

		super.onResume()
		updateAccess()

	}

	private fun updateAccess() {

		IsAllowed = if (Build.VERSION.SDK_INT >= 30) {
			Environment.isExternalStorageManager()
		} else {
			checkSelfPermission(Manifest.permission.WRITE_EXTERNAL_STORAGE) == PackageManager.PERMISSION_GRANTED
		}

		if (IsAllowed) Browser.refresh()

	}

	private fun requestAccess() {

		if (Build.VERSION.SDK_INT < 30) {
			PermissionRequest.launch(arrayOf(Manifest.permission.READ_EXTERNAL_STORAGE, Manifest.permission.WRITE_EXTERNAL_STORAGE))
			return
		}

		try {
			startActivity(Intent(Settings.ACTION_MANAGE_APP_ALL_FILES_ACCESS_PERMISSION, Uri.parse("package:$packageName")))
		} catch (_: ActivityNotFoundException) {
			startActivity(Intent(Settings.ACTION_MANAGE_ALL_FILES_ACCESS_PERMISSION))
		}

	}

	private fun openFile(Target: File) {

		val Request = Intent(Intent.ACTION_VIEW)
			.setDataAndType(addressOf(Target), typeOf(Target))
			.addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION)

		try {
			startActivity(Request)
		} catch (_: ActivityNotFoundException) {
			Browser.Message = "No app here opens this kind of file"
		}

	}

	private fun share(Targets: List<File>) {

		if (Targets.isEmpty()) return

		val Addresses = ArrayList(Targets.map(::addressOf))
		val Held = ClipData.newRawUri(null, Addresses.first())
		for (Address in Addresses.drop(1)) Held.addItem(ClipData.Item(Address))

		val Request = Intent(if (Addresses.size == 1) Intent.ACTION_SEND else Intent.ACTION_SEND_MULTIPLE)
			.setType(Targets.map(::typeOf).distinct().singleOrNull() ?: "*/*")
			.addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION)

		if (Addresses.size == 1) {
			Request.putExtra(Intent.EXTRA_STREAM, Addresses.first())
		} else {
			Request.putParcelableArrayListExtra(Intent.EXTRA_STREAM, Addresses)
		}

		Request.clipData = Held
		startActivity(Intent.createChooser(Request, null))

	}

	private fun addressOf(Target: File) = FileProvider.getUriForFile(this, "app.foldwick.files", Target)

	private fun typeOf(Target: File) = MimeTypeMap.getSingleton().getMimeTypeFromExtension(Target.extension.lowercase()) ?: "application/octet-stream"

}
