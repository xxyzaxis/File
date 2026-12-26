package app.foldwick

import java.io.File
import java.io.IOException
import java.nio.file.Files
import java.nio.file.LinkOption
import java.nio.file.StandardCopyOption

class ActionCancelled : Exception()

object FileActions {

	fun freeName(Folder: File, Name: String): File {

		val Direct = File(Folder, Name)
		if (!exists(Direct)) return Direct

		val Dot = Name.lastIndexOf('.').takeIf { it > 0 } ?: Name.length

		return generateSequence(2) { it + 1 }
			.map { File(Folder, "${Name.substring(0, Dot)} ($it)${Name.substring(Dot)}") }
			.first { !exists(it) }

	}

	fun transfer(Sources: List<File>, Folder: File, IsMove: Boolean, OnProgress: (Int) -> Unit, IsCancelled: () -> Boolean): List<File> {

		val Results = mutableListOf<File>()

		for (Source in Sources) {
			if (Source.isDirectory && !Files.isSymbolicLink(Source.toPath()) && Folder.canonicalFile.toPath().startsWith(Source.canonicalFile.toPath())) {
				throw IOException("${Source.name} cannot go into itself")
			}
		}

		val Total = if (IsMove) 0L else Sources.sumOf(::size)
		var Done = 0L

		for (Source in Sources) {

			if (IsCancelled()) throw ActionCancelled()

			if (IsMove && Source.parentFile == Folder) {
				Results += Source
				continue
			}

			val Target = freeName(Folder, Source.name)

			if (IsMove && Source.renameTo(Target)) {
				Results += Target
				continue
			}

			try {
				copy(Source, Target, IsCancelled) { Bytes ->
					Done += Bytes
					if (Total > 0) OnProgress((Done * 100 / Total).toInt().coerceIn(0, 100))
				}
			} catch (Problem: Exception) {
				delete(Target)
				throw Problem
			}

			if (IsMove) delete(Source)
			Results += Target

		}

		return Results

	}

	fun delete(Target: File) {

		if (Target.isDirectory && !Files.isSymbolicLink(Target.toPath())) {
			for (Child in Target.listFiles().orEmpty()) delete(Child)
		}

		if (!Target.delete() && exists(Target)) throw IOException("${Target.name} could not be deleted")

	}

	fun rename(Target: File, Name: String): File {

		val Clean = Name.trim()

		if (Clean.isEmpty() || Clean == "." || Clean == ".." || Clean.any { it == '/' || it == '\u0000' }) throw IOException("This name cannot be used")
		if (Clean == Target.name) return Target

		val Renamed = File(Target.parentFile, Clean)
		val IsSameIgnoringCase = Clean.equals(Target.name, true)

		if (exists(Renamed) && !IsSameIgnoringCase) throw IOException("$Clean is already here")
		if (!Target.renameTo(Renamed)) throw IOException("${Target.name} could not be renamed")

		return Renamed

	}

	fun createFolder(Folder: File, Name: String): File {

		val Clean = Name.trim()
		if (Clean.isEmpty() || Clean == "." || Clean == ".." || '/' in Clean) throw IOException("This name cannot be used")

		val Created = File(Folder, Clean)

		if (exists(Created)) throw IOException("$Clean is already here")
		if (!Created.mkdir()) throw IOException("The folder could not be created")

		return Created

	}

	fun search(Folder: File, Text: String, IsHiddenShown: Boolean, IsCancelled: () -> Boolean): List<File> {

		val Results = mutableListOf<File>()
		val Waiting = ArrayDeque(listOf(Folder))

		while (Waiting.isNotEmpty() && Results.size < 2000 && !IsCancelled()) {
			for (Child in Waiting.removeFirst().listFiles().orEmpty()) {

				if (!IsHiddenShown && Child.name.startsWith('.')) continue
				if (Child.name.contains(Text, true)) Results += Child
				if (Child.isDirectory && !Files.isSymbolicLink(Child.toPath())) Waiting += Child

			}
		}

		return Results

	}

	fun compareNames(First: String, Second: String): Int {

		var Left = 0
		var Right = 0

		while (Left < First.length && Right < Second.length) {

			if (First[Left].isDigit() && Second[Right].isDigit()) {

				val LeftNumber = First.substring(Left).takeWhile(Char::isDigit)
				val RightNumber = Second.substring(Right).takeWhile(Char::isDigit)
				val LeftValue = LeftNumber.trimStart('0')
				val RightValue = RightNumber.trimStart('0')
				val Order = compareValuesBy(LeftValue, RightValue, String::length, { it })

				if (Order != 0) return Order

				Left += LeftNumber.length
				Right += RightNumber.length
				continue

			}

			val Order = First[Left].lowercaseChar().compareTo(Second[Right].lowercaseChar())
			if (Order != 0) return Order

			Left++
			Right++

		}

		return (First.length - Left).compareTo(Second.length - Right)

	}

	private fun exists(Target: File) = Files.exists(Target.toPath(), LinkOption.NOFOLLOW_LINKS)

	private fun size(Target: File): Long {

		if (Files.isSymbolicLink(Target.toPath())) return 0
		if (Target.isDirectory) return Target.listFiles().orEmpty().sumOf(::size)

		return Target.length()

	}

	private fun copy(Source: File, Target: File, IsCancelled: () -> Boolean, OnBytes: (Long) -> Unit) {

		if (IsCancelled()) throw ActionCancelled()

		if (Files.isSymbolicLink(Source.toPath())) {
			Files.copy(Source.toPath(), Target.toPath(), LinkOption.NOFOLLOW_LINKS, StandardCopyOption.REPLACE_EXISTING)
			return
		}

		if (Source.isDirectory) {

			if (!Target.mkdir()) throw IOException("${Target.name} could not be created")

			val Children = Source.listFiles() ?: throw IOException("${Source.name} could not be read")
			for (Child in Children) copy(Child, File(Target, Child.name), IsCancelled, OnBytes)

			return

		}

		Source.inputStream().use { Input ->
			Target.outputStream().use { Output ->

				val Buffer = ByteArray(256 * 1024)

				while (true) {

					if (IsCancelled()) throw ActionCancelled()

					val Count = Input.read(Buffer)
					if (Count < 0) break

					Output.write(Buffer, 0, Count)
					OnBytes(Count.toLong())

				}

			}
		}

		Target.setLastModified(Source.lastModified())

	}

}
