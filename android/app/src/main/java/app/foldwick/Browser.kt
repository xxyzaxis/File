package app.foldwick

import android.app.Application
import android.content.Context
import android.os.Build
import android.os.Environment
import android.os.storage.StorageManager
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.lifecycle.AndroidViewModel
import androidx.lifecycle.viewModelScope
import java.io.File
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.delay
import kotlinx.coroutines.isActive
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext

data class Item(val File: File, val Name: String, val IsFolder: Boolean, val Size: Long, val Modified: Long, val Inside: String? = null)

data class Place(val Name: String, val Folder: File)

data class Clipboard(val Files: List<File>, val IsMove: Boolean)

enum class SortKey { Name, Size, Date }

class Browser(App: Application) : AndroidViewModel(App) {

	private val Settings = App.getSharedPreferences("settings", Context.MODE_PRIVATE)

	var Places by mutableStateOf(listOf<Place>())
		private set
	var Folder by mutableStateOf<File?>(null)
		private set
	var Archive by mutableStateOf<File?>(null)
		private set
	var Inside by mutableStateOf("")
		private set
	var Items by mutableStateOf(listOf<Item>())
		private set
	var Selected by mutableStateOf(setOf<Item>())
		private set
	var Clipboard by mutableStateOf<Clipboard?>(null)
		private set
	var Search by mutableStateOf("")
		private set
	var Message by mutableStateOf<String?>(null)
	var PasswordRequest by mutableStateOf<((String) -> Unit)?>(null)
		private set
	var Busy by mutableStateOf<String?>(null)
		private set
	var Percent by mutableIntStateOf(0)
		private set
	var IsLoading by mutableStateOf(false)
		private set
	var Sort by mutableStateOf(SortKey.entries[Settings.getInt("sort", 0).coerceIn(0, 2)])
		private set
	var IsHiddenShown by mutableStateOf(Settings.getBoolean("hidden", false))
		private set

	private var Loading: Job? = null
	private var ArchiveLines = listOf<Item>()
	private var ArchivePassword = ""

	@Volatile
	private var IsStopped = false

	fun loadPlaces() {

		val Manager = getApplication<Application>().getSystemService(StorageManager::class.java)
		val Main = Environment.getExternalStorageDirectory()
		val Found = mutableListOf(Place("Phone storage", Main))

		if (Build.VERSION.SDK_INT >= 30) {
			for (Volume in Manager.storageVolumes) {
				val Root = Volume.directory
				if (Root != null && !Volume.isPrimary) Found += Place(Volume.getDescription(getApplication()), Root)
			}
		}

		for ((Name, Kind) in listOf(
			"Downloads" to Environment.DIRECTORY_DOWNLOADS,
			"Camera" to Environment.DIRECTORY_DCIM,
			"Pictures" to Environment.DIRECTORY_PICTURES,
			"Documents" to Environment.DIRECTORY_DOCUMENTS,
			"Music" to Environment.DIRECTORY_MUSIC,
			"Movies" to Environment.DIRECTORY_MOVIES,
		)) {
			val Standard = File(Main, Kind)
			if (Standard.isDirectory) Found += Place(Name, Standard)
		}

		Places = Found

	}

	fun open(Target: File?) {

		Folder = Target
		Archive = null
		Inside = ""
		Search = ""
		Selected = emptySet()
		ArchiveLines = emptyList()
		ArchivePassword = ""
		Items = emptyList()
		refresh()

	}

	fun openArchive(Target: File, Password: String = "") {

		run("Opening ${Target.name}") {

			val Lines = Engine.list(Target.path, Password)
			val Problem = Lines.singleOrNull()?.takeIf { it.startsWith('!') }

			withContext(Dispatchers.Main) {

				if (Problem != null) {
					ask(Problem) { openArchive(Target, it) }
					return@withContext
				}

				ArchiveLines = Lines.map { Line ->
					val Parts = Line.split('\t', limit = 4)
					val Path = Parts[3].trim('/')
					Item(Target, Path.substringAfterLast('/'), Parts[0] == "d", Parts[1].toLongOrNull() ?: 0, Parts[2].toLongOrNull() ?: 0, Path)
				}
				Archive = Target
				ArchivePassword = Password
				Inside = ""
				Search = ""
				Selected = emptySet()
				refresh()

			}

		}

	}

	fun openInside(Path: String) {

		Inside = Path
		Selected = emptySet()
		refresh()

	}

	fun back(): Boolean {

		val Current = Folder

		when {
			Selected.isNotEmpty() -> Selected = emptySet()
			Search.isNotEmpty() -> search("")
			Archive != null && Inside.isNotEmpty() -> openInside(Inside.substringBeforeLast('/', ""))
			Archive != null -> open(Folder)
			Current == null -> return false
			Places.any { it.Folder == Current } -> open(null)
			else -> open(Current.parentFile?.takeIf { it.canRead() })
		}

		return true

	}

	fun search(Text: String) {

		Search = Text
		refresh(if (Text.isEmpty()) 0 else 250)

	}

	fun sortBy(Key: SortKey) {

		Sort = Key
		Settings.edit().putInt("sort", Key.ordinal).apply()
		refresh()

	}

	fun toggleHidden() {

		IsHiddenShown = !IsHiddenShown
		Settings.edit().putBoolean("hidden", IsHiddenShown).apply()
		refresh()

	}

	fun toggle(Target: Item) {
		Selected = if (Target in Selected) Selected - Target else Selected + Target
	}

	fun selectAll() {
		Selected = Items.toSet()
	}

	fun clearSelection() {
		Selected = emptySet()
	}

	fun refresh(Wait: Long = 0) {

		Loading?.cancel()

		val Target = Folder

		if (Target == null) {
			loadPlaces()
			Items = emptyList()
			IsLoading = false
			return
		}

		Loading = viewModelScope.launch {

			delay(Wait)
			IsLoading = true

			val Found = withContext(Dispatchers.IO) {

				val Listed = if (Archive != null) {
					insideItems()
				} else {

					val Files = if (Search.isEmpty()) {
						Target.listFiles().orEmpty().filter { IsHiddenShown || !it.name.startsWith('.') }
					} else {
						FileActions.search(Target, Search, IsHiddenShown) { !isActive }
					}

					Files.map { Item(it, it.name, it.isDirectory, it.length(), it.lastModified()) }

				}

				val Order = when (Sort) {
					SortKey.Name -> Comparator<Item> { First, Second -> FileActions.compareNames(First.Name, Second.Name) }
					SortKey.Size -> compareByDescending { it.Size }
					SortKey.Date -> compareByDescending { it.Modified }
				}

				Listed.sortedWith(compareByDescending<Item> { it.IsFolder }.then(Order))

			}

			Items = Found
			Selected = Selected.intersect(Found.toSet())
			IsLoading = false

		}

	}

	fun copy(IsMove: Boolean) {

		Clipboard = Clipboard(Selected.map { it.File }, IsMove)
		Selected = emptySet()

	}

	fun dropClipboard() {
		Clipboard = null
	}

	fun paste() {

		val Held = Clipboard ?: return
		val Target = Folder ?: return

		Clipboard = null

		run(if (Held.IsMove) "Moving" else "Copying") {
			FileActions.transfer(Held.Files, Target, Held.IsMove, { Percent = it }) { IsStopped }
		}

	}

	fun delete() {

		val Targets = Selected.map { it.File }

		run("Deleting") {
			for (Target in Targets) {
				if (IsStopped) throw ActionCancelled()
				FileActions.delete(Target)
			}
		}

	}

	fun rename(Target: Item, Name: String) = run(null) { FileActions.rename(Target.File, Name) }

	fun createFolder(Name: String) {

		val Target = Folder ?: return
		run(null) { FileActions.createFolder(Target, Name) }

	}

	fun compress(Name: String, Kind: Int, Password: String) {

		val Target = Folder ?: return
		val Sources = Selected.map { it.File.path }.toTypedArray()
		val Clean = Name.trim().replace('/', '_').ifEmpty { "Archive" }
		val Extension = listOf("zip", "7z", "tar.zst")[Kind]

		engine("Compressing", Password, { compress(Name, Kind, it) }) {
			Engine.compress(Sources, File(Target, "$Clean.$Extension").path, Kind, Password)
		}

	}

	fun extract(Password: String = ArchivePassword) {

		val Target = Folder ?: return
		val Source = Archive ?: Selected.firstOrNull()?.File ?: return
		val Only = if (Archive == null) emptyArray() else Selected.mapNotNull { it.Inside }.toTypedArray()

		engine("Extracting", Password, { extract(it) }) { Engine.extract(Source.path, Target.path, Password, Only) }

	}

	fun openInsideFile(Target: Item, OnReady: (File) -> Unit) {

		val Source = Archive ?: return
		val Path = Target.Inside ?: return
		val Cache = File(getApplication<Application>().cacheDir, "open")

		run("Opening ${Target.Name}") {

			Cache.deleteRecursively()
			Cache.mkdirs()

			val Result = Engine.extract(Source.path, Cache.path, ArchivePassword, arrayOf(Path))
			val Ready = Cache.walkTopDown().firstOrNull { it.isFile && it.name == Target.Name }

			withContext(Dispatchers.Main) {
				if (Result.startsWith('!') || Ready == null) Message = "This file could not be opened" else OnReady(Ready)
			}

		}

	}

	fun stop() {

		IsStopped = true
		Engine.cancel()

	}

	fun dismissPassword() {
		PasswordRequest = null
	}

	private fun insideItems(): List<Item> {

		if (Search.isNotEmpty()) return ArchiveLines.filter { it.Name.contains(Search, true) }

		val Prefix = if (Inside.isEmpty()) "" else "$Inside/"
		val Found = linkedMapOf<String, Item>()

		for (Line in ArchiveLines) {

			val Path = Line.Inside ?: continue
			if (!Path.startsWith(Prefix) || Path.length == Prefix.length) continue

			val Rest = Path.substring(Prefix.length)
			val Name = Rest.substringBefore('/')

			if (Name == Rest) {
				Found[Name] = Line
			} else if (Name !in Found) {
				Found[Name] = Item(Line.File, Name, true, 0, Line.Modified, Prefix + Name)
			}

		}

		return Found.values.toList()

	}

	private fun ask(Problem: String, OnPassword: (String) -> Unit) {

		if (Problem != "!password" && Problem != "!wrong") {
			Message = if (Problem == "!cancelled") "Stopped" else "This archive could not be read or written"
			return
		}

		if (Problem == "!wrong") Message = "Wrong password"

		PasswordRequest = { Password ->
			PasswordRequest = null
			OnPassword(Password)
		}

	}

	private fun engine(Title: String, Password: String, OnPassword: (String) -> Unit, Work: () -> String) {
		run(Title, false) {

			val Watching = viewModelScope.launch {
				while (isActive) {
					Percent = Engine.percent()
					delay(150)
				}
			}

			val Result = try {
				Work()
			} finally {
				Watching.cancel()
			}

			withContext(Dispatchers.Main) {

				if (Result.startsWith('!')) {
					ask(Result, OnPassword)
				} else {
					Selected = emptySet()
					Message = "Saved as ${File(Result).name}"
					if (Password.isNotEmpty() && Archive != null) ArchivePassword = Password
				}

			}

		}
	}

	private fun run(Title: String?, IsClearing: Boolean = true, Work: suspend () -> Unit) {

		if (Busy != null) {
			Message = "Wait for the current task to finish"
			return
		}

		IsStopped = false
		Percent = 0
		Busy = Title

		viewModelScope.launch {

			try {
				withContext(Dispatchers.IO) { Work() }
				if (IsClearing) Selected = emptySet()
			} catch (_: ActionCancelled) {
				Message = "Stopped"
			} catch (Problem: Exception) {
				Message = Problem.message ?: "That did not work"
			} finally {
				Busy = null
				refresh()
			}

		}

	}

}
