package app.foldwick

import android.text.format.DateUtils
import android.text.format.Formatter
import android.util.LruCache
import androidx.activity.compose.BackHandler
import androidx.compose.foundation.ExperimentalFoundationApi
import androidx.compose.foundation.Image
import androidx.compose.foundation.clickable
import androidx.compose.foundation.combinedClickable
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.filled.ArrowBack
import androidx.compose.material.icons.automirrored.outlined.InsertDriveFile
import androidx.compose.material.icons.filled.Check
import androidx.compose.material.icons.filled.Close
import androidx.compose.material.icons.filled.ContentCopy
import androidx.compose.material.icons.filled.ContentCut
import androidx.compose.material.icons.filled.ContentPaste
import androidx.compose.material.icons.filled.Delete
import androidx.compose.material.icons.filled.MoreVert
import androidx.compose.material.icons.filled.Search
import androidx.compose.material.icons.filled.Share
import androidx.compose.material.icons.outlined.AudioFile
import androidx.compose.material.icons.outlined.Description
import androidx.compose.material.icons.outlined.Folder
import androidx.compose.material.icons.outlined.FolderZip
import androidx.compose.material.icons.outlined.Image
import androidx.compose.material.icons.outlined.VideoFile
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Button
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.FilterChip
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.LinearProgressIndicator
import androidx.compose.material3.ListItem
import androidx.compose.material3.ListItemDefaults
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Scaffold
import androidx.compose.material3.SnackbarHost
import androidx.compose.material3.SnackbarHostState
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.TopAppBar
import androidx.compose.material3.pulltorefresh.PullToRefreshBox
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.produceState
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.ImageBitmap
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.input.PasswordVisualTransformation
import androidx.compose.ui.text.input.VisualTransformation
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import java.io.File
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext

private val Pictures = LruCache<String, ImageBitmap>(200)

private fun isArchive(Name: String) = Regex("(?i).+\\.(zip|7z|rar|tar|tgz|tbz2?|txz|tzst|gz|bz2|xz|zst|iso)$").matches(Name)

private fun isPicture(Name: String) = Regex("(?i).+\\.(jpe?g|png|webp|gif|bmp|heic|heif|avif)$").matches(Name)

@Composable
fun AccessScreen(OnAllow: () -> Unit) {
	Surface(Modifier.fillMaxSize()) {
		Column(Modifier.fillMaxSize().padding(32.dp), Arrangement.Center, Alignment.CenterHorizontally) {

			Image(painterResource(R.drawable.logo), null, Modifier.size(180.dp))
			Text("Welcome to Foldwick", style = MaterialTheme.typography.headlineSmall)
			Spacer(Modifier.height(12.dp))
			Text("To show and manage your files, Foldwick needs access to them. Nothing leaves your phone.", textAlign = TextAlign.Center, color = MaterialTheme.colorScheme.onSurfaceVariant)
			Spacer(Modifier.height(24.dp))
			Button(OnAllow) { Text("Allow file access") }

		}
	}
}

@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun BrowserScreen(Browser: Browser, OnOpen: (File) -> Unit, OnShare: (List<File>) -> Unit) {

	val Snackbar = remember { SnackbarHostState() }
	var Dialog by rememberSaveable { mutableStateOf("") }
	var IsSearching by rememberSaveable { mutableStateOf(false) }

	LaunchedEffect(Browser.Message) {
		Browser.Message?.let {
			Browser.Message = null
			Snackbar.showSnackbar(it)
		}
	}

	BackHandler(Browser.Folder != null || Browser.Selected.isNotEmpty() || IsSearching) {
		if (IsSearching && Browser.Selected.isEmpty()) {
			IsSearching = false
			Browser.search("")
		} else {
			Browser.back()
		}
	}

	fun press(Target: Item) {
		when {
			Browser.Selected.isNotEmpty() -> Browser.toggle(Target)
			Browser.Archive != null && Target.IsFolder -> Browser.openInside(Target.Inside.orEmpty())
			Browser.Archive != null -> Browser.openInsideFile(Target, OnOpen)
			Target.IsFolder -> {
				IsSearching = false
				Browser.open(Target.File)
			}
			isArchive(Target.Name) -> Browser.openArchive(Target.File)
			else -> OnOpen(Target.File)
		}
	}

	Scaffold(
		snackbarHost = { SnackbarHost(Snackbar) },
		topBar = {
			if (Browser.Selected.isNotEmpty()) {
				SelectionBar(Browser, OnShare) { Dialog = it }
			} else {
				MainBar(Browser, IsSearching, { IsSearching = it }) { Dialog = it }
			}
		},
		bottomBar = { BottomBar(Browser) },
	) { Padding ->
		Column(Modifier.padding(Padding).fillMaxSize()) {

			if (Browser.Folder == null) {
				Places(Browser)
			} else {

				PathBar(Browser)

				PullToRefreshBox(Browser.IsLoading, { Browser.refresh() }, Modifier.fillMaxSize()) {
					if (Browser.Items.isEmpty() && !Browser.IsLoading) {
						LazyColumn(Modifier.fillMaxSize()) {
							item {
								Text(if (Browser.Search.isEmpty()) "Nothing here" else "Nothing found", Modifier.fillMaxWidth().padding(64.dp), textAlign = TextAlign.Center, color = MaterialTheme.colorScheme.onSurfaceVariant)
							}
						}
					} else {
						LazyColumn(Modifier.fillMaxSize()) {
							items(Browser.Items, { it.File.path + "\u0000" + it.Inside }) { ItemRow(it, it in Browser.Selected, Browser.Search.isNotEmpty(), { press(it) }) { Browser.toggle(it) } }
						}
					}
				}

			}

		}
	}

	val Close = { Dialog = "" }

	when (Dialog) {
		"folder" -> TextDialog("New folder", "", "Create", Close) { Browser.createFolder(it) }
		"rename" -> Browser.Selected.singleOrNull()?.let { Target -> TextDialog("Rename", Target.Name, "Rename", Close) { Browser.rename(Target, it) } }
		"compress" -> CompressDialog(Browser, Close)
		"delete" -> AlertDialog(
			onDismissRequest = Close,
			title = { Text("Delete ${Browser.Selected.size} item${if (Browser.Selected.size == 1) "" else "s"}?") },
			text = { Text("They are deleted for good and cannot be brought back.") },
			confirmButton = {
				TextButton({
					Close()
					Browser.delete()
				}) { Text("Delete", color = MaterialTheme.colorScheme.error) }
			},
			dismissButton = { TextButton(Close) { Text("Cancel") } },
		)
	}

	Browser.PasswordRequest?.let { Answer -> TextDialog("Password", "", "OK", Browser::dismissPassword, true, Answer) }

}

@OptIn(ExperimentalMaterial3Api::class)
@Composable
private fun MainBar(Browser: Browser, IsSearching: Boolean, OnSearching: (Boolean) -> Unit, OnDialog: (String) -> Unit) {

	var IsMenuOpen by remember { mutableStateOf(false) }

	TopAppBar(
		title = {
			if (IsSearching) {
				OutlinedTextField(Browser.Search, Browser::search, Modifier.fillMaxWidth().padding(end = 8.dp), placeholder = { Text("Search here") }, singleLine = true)
			} else {
				Text(Browser.Archive?.name ?: Browser.Places.find { it.Folder == Browser.Folder }?.Name ?: Browser.Folder?.name ?: "Foldwick", maxLines = 1, overflow = TextOverflow.Ellipsis)
			}
		},
		navigationIcon = {
			if (Browser.Folder != null) IconButton({
				if (IsSearching) {
					OnSearching(false)
					Browser.search("")
				} else {
					Browser.back()
				}
			}) { Icon(Icons.AutoMirrored.Filled.ArrowBack, "Back") }
		},
		actions = {

			if (Browser.Folder == null) return@TopAppBar
			if (!IsSearching) IconButton({ OnSearching(true) }) { Icon(Icons.Filled.Search, "Search") }
			if (Browser.Archive != null) TextButton({ Browser.extract() }) { Text("Extract") }

			IconButton({ IsMenuOpen = true }) { Icon(Icons.Filled.MoreVert, "More") }

			DropdownMenu(IsMenuOpen, { IsMenuOpen = false }) {

				if (Browser.Archive == null) {
					DropdownMenuItem({ Text("New folder") }, {
						IsMenuOpen = false
						OnDialog("folder")
					})
				}

				DropdownMenuItem({ Text("Select all") }, {
					IsMenuOpen = false
					Browser.selectAll()
				})

				HorizontalDivider()

				for (Key in SortKey.entries) {
					DropdownMenuItem({ Text("Sort by ${Key.name.lowercase()}") }, {
						IsMenuOpen = false
						Browser.sortBy(Key)
					}, trailingIcon = { if (Browser.Sort == Key) Icon(Icons.Filled.Check, null) })
				}

				HorizontalDivider()

				DropdownMenuItem({ Text("Show hidden files") }, {
					IsMenuOpen = false
					Browser.toggleHidden()
				}, trailingIcon = { if (Browser.IsHiddenShown) Icon(Icons.Filled.Check, null) })

			}

		},
	)

}

@OptIn(ExperimentalMaterial3Api::class)
@Composable
private fun SelectionBar(Browser: Browser, OnShare: (List<File>) -> Unit, OnDialog: (String) -> Unit) {

	var IsMenuOpen by remember { mutableStateOf(false) }

	TopAppBar(
		title = { Text("${Browser.Selected.size}") },
		navigationIcon = { IconButton(Browser::clearSelection) { Icon(Icons.Filled.Close, "Clear selection") } },
		actions = {

			if (Browser.Archive != null) {
				TextButton({ Browser.extract() }) { Text("Extract") }
				return@TopAppBar
			}

			IconButton({ Browser.copy(false) }) { Icon(Icons.Filled.ContentCopy, "Copy") }
			IconButton({ Browser.copy(true) }) { Icon(Icons.Filled.ContentCut, "Cut") }
			IconButton({ OnDialog("delete") }) { Icon(Icons.Filled.Delete, "Delete") }
			if (Browser.Selected.none { it.IsFolder }) IconButton({ OnShare(Browser.Selected.map { it.File }) }) { Icon(Icons.Filled.Share, "Share") }
			IconButton({ IsMenuOpen = true }) { Icon(Icons.Filled.MoreVert, "More") }

			DropdownMenu(IsMenuOpen, { IsMenuOpen = false }) {

				val Single = Browser.Selected.singleOrNull()

				if (Single != null) {
					DropdownMenuItem({ Text("Rename") }, {
						IsMenuOpen = false
						OnDialog("rename")
					})
				}

				DropdownMenuItem({ Text("Compress") }, {
					IsMenuOpen = false
					OnDialog("compress")
				})

				if (Single != null && !Single.IsFolder && isArchive(Single.Name)) {
					DropdownMenuItem({ Text("Extract here") }, {
						IsMenuOpen = false
						Browser.extract("")
					})
				}

				DropdownMenuItem({ Text("Select all") }, {
					IsMenuOpen = false
					Browser.selectAll()
				})

			}

		},
	)

}

@Composable
private fun BottomBar(Browser: Browser) {

	val Title = Browser.Busy
	val Held = Browser.Clipboard

	if (Title == null && (Held == null || Browser.Folder == null || Browser.Archive != null)) return

	Surface(tonalElevation = 3.dp) {
		if (Title != null) {
			Column(Modifier.fillMaxWidth().padding(16.dp)) {

				Row(verticalAlignment = Alignment.CenterVertically) {
					Text(Title, Modifier.weight(1f), maxLines = 1, overflow = TextOverflow.Ellipsis)
					TextButton(Browser::stop) { Text("Stop") }
				}

				if (Browser.Percent > 0) LinearProgressIndicator({ Browser.Percent / 100f }, Modifier.fillMaxWidth()) else LinearProgressIndicator(Modifier.fillMaxWidth())

			}
		} else if (Held != null) {
			Row(Modifier.fillMaxWidth().padding(16.dp, 8.dp), verticalAlignment = Alignment.CenterVertically) {

				Text("${Held.Files.size} to ${if (Held.IsMove) "move" else "copy"}", Modifier.weight(1f))
				TextButton(Browser::dropClipboard) { Text("Cancel") }

				Button(Browser::paste) {
					Icon(Icons.Filled.ContentPaste, null, Modifier.size(18.dp))
					Text(" Paste here")
				}

			}
		}
	}

}

@Composable
private fun Places(Browser: Browser) {
	LazyColumn(Modifier.fillMaxSize()) {
		items(Browser.Places, { it.Folder.path }) { Target ->

			val Context = LocalContext.current
			val IsStorage = Target.Folder.path.count { it == '/' } < 4 && Target.Folder.totalSpace > 0 && Browser.Places.none { it !== Target && Target.Folder.startsWith(it.Folder) }

			ListItem(
				headlineContent = { Text(Target.Name) },
				supportingContent = if (!IsStorage) null else {
					{
						Column {
							Text("${Formatter.formatShortFileSize(Context, Target.Folder.usableSpace)} free of ${Formatter.formatShortFileSize(Context, Target.Folder.totalSpace)}")
							LinearProgressIndicator({ 1f - Target.Folder.usableSpace.toFloat() / Target.Folder.totalSpace }, Modifier.fillMaxWidth().padding(top = 6.dp))
						}
					}
				},
				leadingContent = { Icon(Icons.Outlined.Folder, null, tint = MaterialTheme.colorScheme.primary) },
				modifier = Modifier.clickable { Browser.open(Target.Folder) },
			)

		}
	}
}

@Composable
private fun PathBar(Browser: Browser) {

	val Folder = Browser.Folder ?: return
	val Root = Browser.Places.map { it.Folder }.filter { Folder.startsWith(it) }.minByOrNull { it.path.length } ?: Folder
	val Steps = mutableListOf<Pair<String, () -> Unit>>("Home" to { Browser.open(null) })
	val Scroll = rememberScrollState()

	for (Step in generateSequence(Folder) { Current -> Current.parentFile?.takeIf { Current != Root } }.toList().reversed()) {
		Steps += (Browser.Places.find { it.Folder == Step }?.Name ?: Step.name) to { Browser.open(Step) }
	}

	Browser.Archive?.let { Archive ->

		Steps += Archive.name to { Browser.openInside("") }

		val Parts = Browser.Inside.split('/').filter { it.isNotEmpty() }
		for (Index in Parts.indices) Steps += Parts[Index] to { Browser.openInside(Parts.take(Index + 1).joinToString("/")) }

	}

	LaunchedEffect(Steps.size, Scroll.maxValue) { Scroll.scrollTo(Scroll.maxValue) }

	Row(Modifier.fillMaxWidth().horizontalScroll(Scroll).padding(horizontal = 8.dp), verticalAlignment = Alignment.CenterVertically) {
		for ((Index, Step) in Steps.withIndex()) {
			if (Index > 0) Text("›", color = MaterialTheme.colorScheme.onSurfaceVariant)
			TextButton(Step.second) { Text(Step.first, color = if (Index == Steps.lastIndex) MaterialTheme.colorScheme.primary else MaterialTheme.colorScheme.onSurfaceVariant) }
		}
	}

}

@OptIn(ExperimentalFoundationApi::class)
@Composable
private fun ItemRow(Target: Item, IsSelected: Boolean, IsPathShown: Boolean, OnPress: () -> Unit, OnHold: () -> Unit) {

	val Context = LocalContext.current
	val Key = "${Target.File.path}:${Target.Modified}"

	val Picture by produceState(Pictures.get(Key), Key) {

		if (value != null || Target.Inside != null || !isPicture(Target.Name)) return@produceState

		value = withContext(Dispatchers.IO) { thumbnail(Target.File) }
		value?.let { Pictures.put(Key, it) }

	}

	val Details = buildList {
		if (!Target.IsFolder) add(Formatter.formatShortFileSize(Context, Target.Size))
		if (Target.Modified > 0) add(DateUtils.formatDateTime(Context, Target.Modified, DateUtils.FORMAT_SHOW_DATE or DateUtils.FORMAT_ABBREV_ALL or DateUtils.FORMAT_SHOW_YEAR))
		if (IsPathShown) add(Target.Inside?.substringBeforeLast('/', "") ?: Target.File.parentFile?.name.orEmpty())
	}

	val Symbol = when {
		Target.IsFolder -> Icons.Outlined.Folder
		isArchive(Target.Name) -> Icons.Outlined.FolderZip
		isPicture(Target.Name) -> Icons.Outlined.Image
		Regex("(?i).+\\.(mp4|mkv|webm|mov|avi|3gp)$").matches(Target.Name) -> Icons.Outlined.VideoFile
		Regex("(?i).+\\.(mp3|m4a|flac|wav|ogg|opus|aac)$").matches(Target.Name) -> Icons.Outlined.AudioFile
		Regex("(?i).+\\.(txt|md|pdf|docx?|odt|rtf|csv|xlsx?)$").matches(Target.Name) -> Icons.Outlined.Description
		else -> Icons.AutoMirrored.Outlined.InsertDriveFile
	}

	ListItem(
		headlineContent = { Text(Target.Name, maxLines = 1, overflow = TextOverflow.MiddleEllipsis) },
		supportingContent = { Text(Details.filter { it.isNotEmpty() }.joinToString("  ·  "), maxLines = 1) },
		leadingContent = {
			Box(Modifier.size(40.dp), Alignment.Center) {

				val Shown = Picture

				when {
					IsSelected -> Icon(Icons.Filled.Check, "Selected", tint = MaterialTheme.colorScheme.primary)
					Shown != null -> Image(Shown, null, Modifier.fillMaxSize().clip(RoundedCornerShape(6.dp)), contentScale = ContentScale.Crop)
					else -> Icon(Symbol, null, tint = if (Target.IsFolder) MaterialTheme.colorScheme.primary else MaterialTheme.colorScheme.onSurfaceVariant)
				}

			}
		},
		colors = ListItemDefaults.colors(containerColor = if (IsSelected) MaterialTheme.colorScheme.secondaryContainer else Color.Transparent),
		modifier = Modifier.combinedClickable(onClick = OnPress, onLongClick = OnHold),
	)

}

private fun thumbnail(Target: File): ImageBitmap? {

	val Bounds = android.graphics.BitmapFactory.Options().apply { inJustDecodeBounds = true }
	android.graphics.BitmapFactory.decodeFile(Target.path, Bounds)
	if (Bounds.outWidth <= 0) return null

	val Options = android.graphics.BitmapFactory.Options()
	Options.inSampleSize = Integer.highestOneBit((minOf(Bounds.outWidth, Bounds.outHeight) / 120).coerceAtLeast(1))

	return android.graphics.BitmapFactory.decodeFile(Target.path, Options)?.asImageBitmap()

}

@Composable
private fun TextDialog(Title: String, Start: String, Action: String, OnClose: () -> Unit, IsPassword: Boolean = false, OnDone: (String) -> Unit) {

	var Value by remember { mutableStateOf(Start) }

	AlertDialog(
		onDismissRequest = OnClose,
		title = { Text(Title) },
		text = {
			OutlinedTextField(
				Value,
				{ Value = it },
				singleLine = true,
				visualTransformation = if (IsPassword) PasswordVisualTransformation() else VisualTransformation.None,
				keyboardOptions = if (IsPassword) KeyboardOptions(keyboardType = KeyboardType.Password) else KeyboardOptions.Default,
			)
		},
		confirmButton = {
			TextButton({
				OnClose()
				OnDone(Value)
			}, enabled = Value.isNotBlank()) { Text(Action) }
		},
		dismissButton = { TextButton(OnClose) { Text("Cancel") } },
	)

}

@Composable
private fun CompressDialog(Browser: Browser, OnClose: () -> Unit) {

	val First = Browser.Selected.firstOrNull()
	var Name by remember { mutableStateOf(if (Browser.Selected.size == 1 && First != null) First.File.nameWithoutExtension else Browser.Folder?.name ?: "Archive") }
	var Password by remember { mutableStateOf("") }
	var Kind by remember { mutableStateOf(0) }

	AlertDialog(
		onDismissRequest = OnClose,
		title = { Text("Compress") },
		text = {
			Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {

				OutlinedTextField(Name, { Name = it }, label = { Text("Name") }, singleLine = true)

				Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
					for ((Index, Label) in listOf("ZIP", "7z", "tar.zst").withIndex()) FilterChip(Kind == Index, { Kind = Index }, { Text(Label) })
				}

				if (Kind < 2) OutlinedTextField(Password, { Password = it }, label = { Text("Password (optional)") }, singleLine = true, visualTransformation = PasswordVisualTransformation())

			}
		},
		confirmButton = {
			TextButton({
				OnClose()
				Browser.compress(Name, Kind, if (Kind < 2) Password else "")
			}, enabled = Name.isNotBlank()) { Text("Compress") }
		},
		dismissButton = { TextButton(OnClose) { Text("Cancel") } },
	)

}
